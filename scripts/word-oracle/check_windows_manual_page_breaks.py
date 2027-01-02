"""Compare DOCX page-break layout and vector PDF with Windows Word."""
import argparse
from collections import Counter, defaultdict
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from zipfile import ZipFile

import pymupdf

from check_platform_coordinates import (
    ROOT, assert_original_vector_borders, assert_pending_pdf_text, compare, emf_glyphs,
    extract_fonts, pdf_origins, require,
)
from check_windows_font_coordinates import require_original_font_programs_registered
from generate_windows_mirrored_table_page_cases import mirrored_table_page_variants
from generate_windows_floating_tab_stop_cases import (
    PREFIX as FLOATING_TAB_STOP_PREFIX, cases as floating_tab_stop_cases,
)
from generate_windows_floating_multi_tab_cases import (
    PREFIX as FLOATING_MULTI_TAB_PREFIX, cases as floating_multi_tab_cases,
)
from generate_windows_right_float_tab_cases import (
    PREFIX as RIGHT_FLOAT_TAB_PREFIX, cases as right_float_tab_cases,
)
from generate_windows_paragraph_edge_tab_cases import (
    PREFIX as PARAGRAPH_EDGE_TAB_PREFIX, cases as paragraph_edge_tab_cases,
    LATER_FLOAT_PREFIX as LATER_FLOAT_TAB_PREFIX, later_float_cases,
)
from generate_windows_floating_line_ending_cases import (
    PREFIX as FLOATING_LINE_ENDING_PREFIX, cases as floating_line_ending_cases,
)
from generate_windows_floating_table_break_cases import (
    PREFIX as FLOATING_PREFIX, cases as floating_cases,
)
from generate_windows_floating_table_continuation_cases import (
    PREFIX as FLOATING_CONTINUATION_PREFIX, cases as floating_continuation_cases,
)
from generate_windows_floating_table_overlap_cases import (
    PREFIX as FLOATING_OVERLAP_PREFIX, cases as floating_overlap_cases,
)
from generate_windows_floating_table_word_wrap_cases import (
    PREFIX as FLOATING_WORD_WRAP_PREFIX, cases as floating_word_wrap_cases,
)
from generate_windows_floating_table_wrap_cases import (
    PREFIX as FLOATING_WRAP_PREFIX, cases as floating_wrap_cases,
)
from generate_windows_floating_terminal_run_cases import (
    PREFIX as FLOATING_TERMINAL_RUN_PREFIX, cases as floating_terminal_run_cases,
)
from generate_windows_nested_table_alignment_cases import (
    PREFIX as NESTED_ALIGNMENT_PREFIX, cases as nested_alignment_cases,
)
from generate_windows_nested_table_depth_cases import (
    PREFIX as NESTED_DEPTH_PREFIX, cases as nested_depth_cases,
)
from generate_windows_nested_table_overflow_cases import (
    PREFIX as NESTED_OVERFLOW_PREFIX, context_cases as nested_overflow_cases,
    row_height_cases as nested_row_height_cases,
)
from generate_windows_nested_table_page_break_cases import (
    PREFIX as NESTED_TABLE_PREFIX, cases as nested_table_cases,
)
from generate_windows_nested_table_preferred_cases import (
    PREFIX as NESTED_PREFERRED_PREFIX, cases as nested_preferred_cases,
)
from generate_windows_page_break_cases import MODES, cases as manual_cases
from generate_windows_styled_page_break_cases import PREFIX as STYLED_PREFIX, cases as styled_cases
from generate_windows_table_page_break_cases import PREFIX as TABLE_PREFIX, cases as table_cases
from generate_windows_vertical_table_break_cases import (
    PREFIX as VERTICAL_PREFIX, cases as vertical_cases,
)

WORD_VERSION = '16.0.19127.20936'
FIXTURES = ROOT / 'public/fixtures'
CAPTURE_ROOT = ROOT / 'tests/word-oracle/windows'
FLOATING_RULE_CASES = {
    f'{FLOATING_OVERLAP_PREFIX}right-{rule}-compat{mode}'
    for rule in ('left-rule', 'right-rule', 'border', 'asymmetric-rules')
    for mode in MODES
}


def inline_page_break_cases():
    return {
        'hyperlink-one-run', 'hyperlink-three-runs', 'hyperlink-break-only',
        'hyperlink-continues-after', 'hyperlink-begins-with-break', 'bookmark-break-only',
        'inline-control-one-run', 'inline-control-three-runs', 'inline-control-break-only',
        'inline-control-after-break',
    }


def floating_table_text_frame_cases():
    origins = ('right-anchor-centered', 'right-anchor-left-text', 'right-anchor-right-text',
               'left-anchor-centered', 'center-anchor-centered', 'absolute-anchor-centered',
               'right-anchor-small-width', 'right-anchor-large-width', 'right-anchor-wide-width',
               'right-anchor-explicit-margins', 'right-anchor-left-margins', 'right-anchor-style-removed')
    alignments = ('left', 'center', 'right')
    padding = ((0, 0), (5, 5), (20, 20), (108, 108), (0, 108), (108, 0))
    margins = {'asym': padding, 'center': padding, 'missing-right': ((0, 0), (108, 108)),
               'two-cols': ((0, 0), (108, 108), (0, 108))}
    return ({f'origin-{case}' for case in origins}
            | {f'borders-left-{left}-right-{right}-{alignment}'
               for left, right in ((0, 8), (8, 0), (4, 12), (12, 4)) for alignment in alignments}
            | {f'margins-{case}-pad-{left}-{right}-{alignment}'
               for case, pairs in margins.items() for left, right in pairs for alignment in alignments}
            | {f'leading-{anchor}-pad-{left}-{right}-{alignment}' for anchor in ('left', 'absolute')
               for left, right in padding for alignment in alignments}
            | {f'wrap-{anchor}-pad-{pad}-border-4-{right}' for anchor in alignments
               for pad in (0, 108) for right in (4, 12)})


def floating_table_default_frame_cases():
    return {f'{alignment}-gap-{gap}' for alignment in ('left', 'right')
            for gap in (0, 10, 20, 80, 180)}


def floating_table_terminal_mark_cases():
    # The dot is in a separate run in an explicitly left-aligned paragraph.
    return {f'left-{mark}-gap-{gap}' for mark in ('dot', 'comma', 'none', 'colon', 'bang', 'question')
            for gap in (70, 80, 90, 100)}


def floating_table_terminal_gap_cases():
    return {f'{side}-{rule}-gap-{gap}' for side in ('left', 'right')
            for rule in ('plain', 'ruled') for gap in range(0, 200, 10)}


def nested_resized_cases():
    return {f'{layout}-{width}' for layout in ('autofit', 'fixed')
            for width in ('absolute', 'auto', 'full')}


def nested_percent_resize_cases():
    return {'w2059', 'w2060', 'w2061', 'w2160'}


def spaced_border_content_cases():
    rules = ('no-rule', 'only-left', 'only-right', 'only-inner', 'thin-all',
             'strong-all', 'cell-sides', 'frame-and-cell-sides')
    return {f'{phase}-{rule}' for phase in ('before', 'resized') for rule in rules}


def nested_table_advance_cases():
    samples = ('arial-a', 'arial-av', 'arial-f', 'arial-w', 'calibri-w', 'times-w')
    return {f'{sample}-{weight}' for sample in samples for weight in ('regular', 'italic')}


def nested_autofit_advance_cases():
    return {f'{phase}-{case}' for phase in ('before', 'after')
            for case in nested_table_advance_cases()}


def nested_autofit_resize_cases():
    bases = {f'n{length}-{sample}' for length in (22, 23, 24)
             for sample in ('edge', 'rightedge')}
    return ({f'before-{base}' for base in bases}
            | {f'after-{base}-w{width}' for base in bases for width in (55, 65, 75, 90)})


def nested_autofit_floor_cases():
    widths = (8000, 8200, 8280, 8340, 8380, 8400, 8410, 8420, 8440, 8460, 8480, 8500)
    return {f'{sample}-{width}' for sample in ('edge', 'rightedge') for width in widths}


def nested_autofit_twip_cases():
    widths = {'absolute': range(1496, 1500), 'percentage': range(4644, 4647)}
    return {f'{kind}-{sample}-{width}' for kind, values in widths.items()
            for sample in ('edge', 'rightedge') for width in values}


def nested_autofit_parent_save_cases():
    return {'same-run', 'separate-run', 'separate-paragraph', 'grid-change'}


def nested_autofit_batch_resize_cases():
    return {f'{kind}-n{length}-{position}' for kind in ('repeat', 'shorten')
            for length in (22, 23, 24) for position in ('edge', 'rightedge')}


def nested_autofit_insert_then_resize_cases():
    return {f'{position}-w{width}-insert{count}' for position in ('edge', 'rightedge')
            for width in (45, 65, 85) for count in (8, 12)}


def nested_autofit_implicit_frame_cases():
    return {'implicit', 'indent-zero', 'indent-ten', 'table', 'table-indent-zero', 'cell'}


def nested_autofit_text_content_cases():
    return {f'{count}-n{length}-{position}' for count in ('four', 'eight', 'twelve')
            for length in (22, 23, 24) for position in ('edge', 'rightedge')}


def nested_autofit_text_frame_cases():
    return {f'{position}-{width}' for position in ('edge', 'rightedge')
            for width in (600, 612, 620)}


def nested_autofit_text_margin_cases():
    return {f'margins-{left}-{right}' for left, right in ((0, 0), (10, 30), (30, 10), (30, 0))} | {
        'uncapped-edge', 'uncapped-rightedge',
    }


def nested_autofit_text_indent_cases():
    return {'0', '20'}


def nested_autofit_text_overflow_cases():
    return {f'{position}-{width}' for position in ('edge', 'rightedge')
            for width in (8240, 8280, 8320)}


def nested_autofit_cell_margin_weight_cases():
    margins = ('0-0-25-45', '10-10-10-20', '20-25-15-5', '60-0-0-0')
    return {f'{position}-{page}-{margin}' for position in ('edge', 'rightedge')
            for page in (612, 720) for margin in margins}


def nested_autofit_three_column_cases(hosts=(1, 2)):
    return {f'{host}-{length}-{margins}-{page}' for host in hosts for length in (10, 22)
            for margins in ('table', 'individual') for page in (612, 650, 690, 900)}


def nested_autofit_host_first_cases():
    return nested_autofit_three_column_cases((0,))


def nested_autofit_child_margin_cases():
    margins = ('0-0-20-40', '40-5-0-0', '2-9-3-8', '10-30-10-30')
    return {f'{margin}-{page}' for margin in margins for page in (612, 900)}


def nested_autofit_four_column_cases():
    return {f'{host}-{order}-{margin}-{page}' for host in (0, 2, 3)
            for order in ('mn', 'nm') for margin in ('10-30', '30-10')
            for page in (700, 755, 820, 1000)}


def nested_autofit_two_host_cases():
    return {f'{text_column}-{page}' for text_column in (0, 1, 2)
            for page in (612, 690, 770, 900)}


def nested_fixed_parent_width_cases():
    widths = (2500, 2823, 2954, 2963, 3023, 3043)
    return {f'{sample}-{width}' for sample in ('edge', 'rightedge') for width in widths}


def nested_fixed_grid_fit_cases():
    shapes = ('equal', 'unequal', 'descending', 'middle-largest')
    margins = ('table', 'individual')
    return ({f'baseline-{shape}-{budget}' for shape in shapes for budget in (2801, 2903, 3001, 3103)}
            | {f'margins-{shape}-{margin}-{budget}' for shape in shapes for margin in margins
               for budget in (2800, 2903, 3103)}
            | {f'host-{shape}-{margin}-{padding}' for shape in ('unequal', 'middle-largest')
               for margin in margins for padding in ('0-0', '20-35')}
            | {f'width-{columns}-{kind}-{budget}' for columns in (2, 3, 4)
               for kind in ('full', 'percentage', 'absolute') for budget in (2800, 2904, 3000, 3104)})


def nested_fixed_variable_row_cases():
    rows = ('crossed', 'crossed-first', 'diff-margins', 'diff-margins-first',
            'left-first', 'margins-first-only', 'margins-second-only', 'one-column',
            'right-first', 'rotated', 'rotated-first', 'same', 'same-margins',
            'split-equal', 'wide-first', 'wide-second', 'widest-opposite-padding',
            'width-and-margins', 'width-and-margins-first')
    return {f'{row}-{width}-{budget}' for row in rows for width in ('full', 'absolute')
            for budget in (2701, 2903, 3103, 3701)}


def nested_fixed_mixed_width_cases():
    mixed = {
        'core': (('absolute-control', 'all-pct', 'one-pct', 'alternating-absolute',
                  'alternating-pct', 'pct-short-total', 'pct-over-total', 'pct-rows-opposed',
                  'one-auto', 'one-nil', 'all-auto', 'one-auto-one-pct'), (2701, 2903, 3103, 3701)),
        'ties': (('single-fraction-first', 'single-fraction-middle', 'single-fraction-last',
                  'two-fractions', 'two-fractions-near-total', 'two-fractions-above-total',
                  'two-fractions-same-tie'), (2702, 2770, 2902, 3102)),
        'order': (('pct25-abs-pct50', 'pct50-abs-pct25', 'abs-pct25-pct50', 'abs-pct50-pct25',
                   'pct25-pct50-abs', 'pct50-pct25-abs'), (2701, 2702, 2703, 2704)),
        'margins': (('one-pct-first-margins', 'one-pct-mid-margins', 'all-pct-margins',
                     'two-pct-margins', 'two-pct-near-margins', 'two-pct-above-margins'),
                    (2701, 2702, 3102, 3701)),
    }
    automatic = ('auto-auto', 'nil-auto', 'missing-missing', 'auto-nil', 'auto-dxa',
                 'dxa-auto', 'auto-pct', 'pct-auto')
    return ({f'{group}-{case}-{width}-{budget}' for group, (cases, budgets) in mixed.items()
             for case in cases for width in ('full', 'absolute') for budget in budgets}
            | {f'auto-{case}-{grid}-{budget}' for case in automatic for grid in (420, 700, 1100, 1400)
               for budget in (2702, 3701)}
            | {f'near-{position}-abs{order}-full-{budget}' for position in ('first', 'middle', 'last')
               for order in ('', '-reversed') for budget in range(2697, 2707)})


def nested_fixed_percent_limit_cases():
    probes = (
        ('before', ('all-no-zero', 'clipped-margins-no-zero', 'clipped-no-zero', 'mixed-no-zero',
                    'mixed-reversed-no-zero', 'tie-abs-first'),
         (2697, 2699, 2701, 2702, 2703, 2705, 2770, 2903, 3099, 3101, 3102, 3103, 3105, 3701)),
        ('columns', ('four-above-total', 'four-mixed', 'four-mixed-margins', 'four-near-total',
                     'four-one-pct', 'four-pct', 'four-zeroed-pct', 'two-auto', 'two-exact-total',
                     'two-mixed', 'two-mixed-reversed', 'two-near-total'), (2701, 2702, 2903, 3103, 3701)),
        ('limits', ('near-abs-first', 'near-abs-last', 'near-equal', 'near-margins', 'near-middle-reversed',
                    'near-unequal', 'near-width-boundary', 'zero-all-percentage', 'zero-different-margins',
                    'zero-first', 'zero-last', 'zero-vs-auto', 'zero-vs-percentage', 'zero-vs-width'),
         (2697, 2702, 2770, 2903, 3102, 3701)),
        ('limits', ('near-middle',), (2697, 2770, 3102)),
        ('limits', ('zero-middle',), (2697, 3102)),
        ('sweep', ('clipped-high-margins',), (2697, 2701, 2703, 2705, 3099, 3101, 3102, 3105)),
        ('sweep', ('half-tie-reversed-three', 'half-tie-three', 'zero-small-margins'),
         (2697, 2699, 2701, 2702, 2703, 2705, 3099, 3101, 3102, 3103, 3105, 3701)),
        ('sweep', ('half-tie-two',), (2697, 2699, 2703, 2705, 3099, 3101, 3102, 3105)),
        ('sweep', ('zero-high-margins',), (2699, 2701, 2703, 2705, 3099, 3101, 3103, 3105)),
        ('sweep', ('zero-sweep',), (2701, 2703, 2705, 3099, 3101, 3105)),
        ('zero', ('zero-abs-first', 'zero-authored', 'zero-balanced', 'zero-both-percent',
                  'zero-margins', 'zero-single-positive'), (2699, 2702, 2770, 2903, 3103, 3701)),
        ('zero', ('zero-control',), (2699, 2770)),
    )
    return {f'{group}-{case}-full-{budget}' for group, cases, budgets in probes
            for case in cases for budget in budgets}


def nested_fixed_minimum_width_cases():
    floors = ('all-zero-two', 'all-zero-four', 'zero-absolute', 'zero-absolute-reversed',
              'one-percent-leading', 'one-percent-trailing', 'one-positive',
              'zero-overflowed-margin', 'large-absolute-insets', 'zero-leads-near-full',
              'zero-naive-and-positive')
    sweep = ('all-zero-margins', 'all-zero-crossed-margins', 'zero-dxa-padding',
             'zero-dxa-padding-reversed', 'zero-dxa-below-padding', 'zero-dxa-three-columns',
             'one-twentieth-percent-zero', 'two-percent-zero', 'one-unit-no-zero',
             'two-percent-no-zero', 'abs-before-both', 'abs-after-both', 'abs-between-both',
             'abs-interleaved')
    wide = ('five-absolute-after', 'five-absolute-before', 'five-three-positive', 'five-small-positive',
            'five-variable-rows', 'six-separated', 'six-four-absolute', 'six-unequal', 'six-zero-only',
            'six-zero-and-absolute', 'six-zero-mid')
    return ({f'floor-{case}-{width}-{budget}' for case in floors for width in ('full', 'absolute')
             for budget in (120, 240, 420, 903, 2701)}
            | {f'sweep-{case}-full-{budget}' for case in sweep
               for budget in (110, 119, 120, 139, 159, 160, 161, 179, 180, 181, 223, 239, 240, 246,
                              249, 319, 320, 321, 420, 903, 2699, 2701, 2702, 2703)}
            | {f'wide-{case}-full-{budget}' for case in wide
               for budget in (492, 900, 1300, 2699, 2700, 2701, 2702, 2703, 3103)})


def collapsed_border_content_cases():
    regular = ('no-rules', 'weak', 'strong', 'one-inside', 'one-outer',
               'explicit-zero', 'explicit-small', 'explicit-large')
    asymmetric = ('balanced-threshold', 'left-six', 'left-three',
                  'only-inside-right-padding', 'right-six')
    return ({f'plain-{case}' for case in regular}
            | {f'{kind}-{case}' for kind in ('nested', 'resized') for case in regular + asymmetric})


CAPTURES = (
    ('manual-page-breaks', 'f2c15c0c2414b557b653687f8bb355c59740163e6add384e1825a8a8d6394fdb',
     'word-windows-edge-page-break-', manual_cases, ()),
    ('inline-page-breaks', '9be9220a6d45bd73b4f782e57fa8285caa2b34814868c412bea7420e40d7221f',
     'word-windows-edge-inline-page-break-', inline_page_break_cases, ('--unclipped-tables',)),
    ('styled-page-breaks', '686f4826e19a1af9dbd12296388bb672364e2a6da71f4d0f207d180247785883',
     STYLED_PREFIX, styled_cases, ()),
    ('table-page-breaks', '4ef3859c6fffd2a75cc1a2249c892b6e8bdeebe5d70cc6b7f0df31faf2af8d93',
     TABLE_PREFIX, table_cases, ('--painted-table-headers',)),
    ('nested-table-page-breaks', '67b36135e2762d18e21827129c283296342665742b58dbfc661846949a8ffde2',
     NESTED_TABLE_PREFIX, nested_table_cases, ('--painted-table-headers',)),
    ('nested-table-overflow', 'be6a8f683f4eea6c88d8e6afc3eaaa7a93349937bf0a79bc33f62163e8dad30e',
     NESTED_OVERFLOW_PREFIX, nested_overflow_cases, ('--painted-table-headers',)),
    ('nested-table-row-heights', '7636bbce032a413ba14cfe9ca0bfb2c69830c497b6169e68a1f3356867dc8d64',
     NESTED_OVERFLOW_PREFIX, nested_row_height_cases, ('--unclipped-tables',)),
    ('nested-table-alignment', '3c082a14852f0c2c1725ba83cc676eb2c5fcb4a2cd653b7d1a5b3716520f1e02',
     NESTED_ALIGNMENT_PREFIX, nested_alignment_cases, ('--unclipped-tables',)),
    ('nested-table-depth', '9e02614367b540168a00c2f8f11a4d83396930696c5876a0a6f5f873ede50d42',
     NESTED_DEPTH_PREFIX, nested_depth_cases, ('--unclipped-tables',)),
    ('nested-table-preferred-widths', '1ee621a881cba218780c9423e1566b9db830d72e0cca1e8675e630e870e2681d',
     NESTED_PREFERRED_PREFIX, nested_preferred_cases, ('--unclipped-tables',)),
    ('nested-table-resize', '40be43660a428dc8783e2b16dbbc26f6883c73342cdda3762c00fa7ee5d62bfa',
     'word-windows-edge-nested-resized-', nested_resized_cases, ('--unclipped-tables',)),
    ('table-cell-border-content', '3e90959682d1ef097e157ab2cbe17af8a996b66080be561e9fdd39b79c5108b4',
     'word-windows-edge-border-content-', collapsed_border_content_cases, ('--unclipped-tables',)),
    ('nested-table-percent-resize', '23ec5828f242906c655fb6e636915ce5bebdc0ff6fd49746110e1076fba84a88',
     'word-windows-edge-nested-percent-resized-', nested_percent_resize_cases, ('--unclipped-tables',)),
    ('spaced-table-border-content', '2ae9c231f0f24f1db3ffb1dcf4d2750e0cd26d1532db6875e3478bba55f5732b',
     'word-windows-edge-spaced-border-content-', spaced_border_content_cases, ('--unclipped-tables',)),
    ('nested-autofit-advances', 'f9c1d198abd4127a2b18565b9a5ed3c0d6d6bbec3a8127750afb3dbd08255d30',
     'word-windows-edge-nested-autofit-advance-', nested_autofit_advance_cases, ('--unclipped-tables',)),
    ('nested-autofit-resize', 'ff433fbc065d00c29fedcf9b4883aed2315360573e697f3a9628b0ad41b4cdce',
     'word-windows-edge-nested-autofit-resize-', nested_autofit_resize_cases, ('--unclipped-tables',)),
    ('nested-autofit-floors', '1cee360c6106b320e55b1bee7305b65690d451635396683b3d28b346ba4ce173',
     'word-windows-edge-nested-autofit-floor-', nested_autofit_floor_cases, ('--unclipped-tables',)),
    ('nested-autofit-twip-rounding', '9d245fc3f85d693bf8ebe5ba8d0e68f0f135e0ad4f2a874f3129e228f6bac3cc',
     'word-windows-edge-nested-autofit-twip-', nested_autofit_twip_cases, ('--unclipped-tables',)),
    ('nested-autofit-parent-save', '20baa90e1c64349caa5e4f62d176c79ae90d7613b52d7ada1714fa53a7992587',
     'word-windows-edge-nested-autofit-parent-save-', nested_autofit_parent_save_cases, ('--unclipped-tables',)),
    ('nested-autofit-batch-resize', 'e5b5025d5a739bb0d0600b7f8480e4445dfd6e9bbebe5d326094ab22e986165b',
     'word-windows-edge-nested-autofit-batch-', nested_autofit_batch_resize_cases, ('--unclipped-tables',)),
    ('nested-autofit-insert-then-resize', 'da85a47acd53ce3a5fdab52afdb940fb38a655415a9cbd4b0189ef42730433bf',
     'word-windows-edge-nested-autofit-insert-then-resize-', nested_autofit_insert_then_resize_cases, ('--unclipped-tables',)),
    ('nested-autofit-implicit-frame', '5afd2f9d7807d30ae6ea9bfb9a1ee386a896dcbac818aca6368f22a6e7814f3f',
     'word-windows-edge-nested-autofit-implicit-frame-', nested_autofit_implicit_frame_cases, ('--unclipped-tables',)),
    ('nested-autofit-text-content', 'b05ee7303b2be4060258c44b6e8f422e798dea9598dc99cb8777214c11eff62f',
     'word-windows-edge-nested-autofit-text-content-', nested_autofit_text_content_cases, ('--unclipped-tables',)),
    ('nested-autofit-text-frame', 'cf6ddf00d54d91060ba4300bb2854f5795c5174c1fea5341c3bbd7957c934da1',
     'word-windows-edge-nested-autofit-text-frame-', nested_autofit_text_frame_cases, ('--unclipped-tables',)),
    ('nested-autofit-text-margins', '4655cc387ae017dc7e0231b2cc2c774d4fa0d9f5bec67a235e3fb79a6068ecec',
     'word-windows-edge-nested-autofit-text-margins-', nested_autofit_text_margin_cases, ('--unclipped-tables',)),
    ('nested-autofit-text-indents', 'e028a6919acaa28f95873a3ad6f5c1aac4a4936155ab72c9a7d66c261083e2aa',
     'word-windows-edge-nested-autofit-text-indent-', nested_autofit_text_indent_cases, ('--unclipped-tables',)),
    ('nested-autofit-text-resize', '211ea877a390cbc7d58e9eb70b9eb843910b1436fa02a17d07eda4fc14567168',
     'word-windows-edge-nested-autofit-text-resize-', nested_autofit_text_frame_cases, ('--unclipped-tables',)),
    ('nested-autofit-text-overflow', '45f6f45cbda73e9fdd2462dd398c22974d1c9790ceb05e296df70943d161aedb',
     'word-windows-edge-nested-autofit-text-overflow-', nested_autofit_text_overflow_cases, ('--unclipped-tables',)),
    ('nested-autofit-cell-margin-weights', '52c4b8ea80dbb19c3b2174760d9b6cbcc2fb0d27685b1965be2e36b39216d267',
     'word-windows-edge-nested-autofit-cell-margin-weights-', nested_autofit_cell_margin_weight_cases, ('--unclipped-tables',)),
    ('nested-autofit-three-column-clamp', 'c1985e68cd9297ebed48609bd889a20a0ecf2963020ebb5b4dc1eda1cd3c914f',
     'word-windows-edge-nested-autofit-three-column-clamp-', nested_autofit_three_column_cases, ('--unclipped-tables',)),
    ('nested-autofit-host-first', '7fd77c7a3c99418d65ad6850a704e2b03e95fab0361267cb5faa64f1e636df3f',
     'word-windows-edge-nested-autofit-host-first-', nested_autofit_host_first_cases, ('--unclipped-tables',)),
    ('nested-autofit-child-margins', '8a647aa23411efd0f5df637c95dec1aff219aae1b33da83837f05ca17fca28be',
     'word-windows-edge-nested-autofit-child-margins-', nested_autofit_child_margin_cases, ('--unclipped-tables',)),
    ('nested-autofit-four-column-margins', '4f16a90d49bf5630f8d5526d1d98667a23b48f9369d66acd1db4703d8c72aba6',
     'word-windows-edge-nested-autofit-four-column-margins-', nested_autofit_four_column_cases, ('--unclipped-tables',)),
    ('nested-autofit-two-nested-hosts', 'cd39f3e2acf173c90136b8dbbb45528738345ed24398f8313689adc8f13c087e',
     'word-windows-edge-nested-autofit-two-nested-hosts-', nested_autofit_two_host_cases, ('--unclipped-tables',)),
    ('nested-fixed-advances', '842bd436081f746899214dc718aa4371d16ae5d0ab7049a61c5742960f3e0920',
     'word-windows-edge-nested-fixed-advance-', nested_table_advance_cases, ('--unclipped-tables',)),
    ('nested-fixed-parent-widths', '88c2b573ec528d89c9797815aef9c6b1373b1b4f53985fc2420cc02f4d379595',
     'word-windows-edge-nested-fixed-floor-', nested_fixed_parent_width_cases, ('--unclipped-tables',)),
    ('nested-fixed-grid-fit', 'dd83a184031b57208324f102eb1797f37a7e2d4dcdd54bb1c416514d0045a756',
     'word-windows-edge-nested-fixed-grid-fit-', nested_fixed_grid_fit_cases, ('--unclipped-tables',)),
    ('nested-fixed-variable-rows', 'f11e49bd496af8243ed8edf17c689392af4b6df6b71c8354243d1d88ac98b7f2',
     'word-windows-edge-nested-fixed-variable-rows-', nested_fixed_variable_row_cases, ('--unclipped-tables',)),
    ('nested-fixed-mixed-widths', 'fefe9c0be201338ccf623e6ed759a03df23a83a4fb38e352de36b84993e9b183',
     'word-windows-edge-nested-fixed-mixed-widths-', nested_fixed_mixed_width_cases, ('--unclipped-tables',)),
    ('nested-fixed-percent-limits', '8ce176a4901a66104751f232c08cb999536c7476458b71059f2bd1d25054142f',
     'word-windows-edge-nested-fixed-percent-limits-', nested_fixed_percent_limit_cases, ('--unclipped-tables',)),
    ('nested-fixed-minimum-widths', '25158f06b4546dcb732232609e903b3391a192c5679bd979bb9ff7e7874798c2',
     'word-windows-edge-nested-fixed-minimum-widths-', nested_fixed_minimum_width_cases, ('--unclipped-tables',)),
    ('vertical-table-breaks', '4a4efe07c6bfea1a917d769e8e83b03771e21c22346a401fd479ea617c9afdc3',
     VERTICAL_PREFIX, vertical_cases, ('--unclipped-tables',)),
    ('floating-table-breaks', '1248e0018b2b0be91b1edd5b979b885eb40b0bf29cf9c27119244c2b6974a04c',
     FLOATING_PREFIX, floating_cases, ('--painted-table-headers',)),
    ('floating-table-continuations', '7218048a1b7352bc06dd1d97af0d31ec9b3baf05ae96a5c8ccf499717baf3d26',
     FLOATING_CONTINUATION_PREFIX, floating_continuation_cases, ('--painted-table-headers',)),
    ('floating-table-wrap', 'd0de67e96a9f4085373fddb908b350544f3a98a174ba77ed9a429f278b01e497',
     FLOATING_WRAP_PREFIX, floating_wrap_cases, ('--painted-table-headers',)),
    ('floating-table-overlap', '32d44eaed9065a08a61c4fd5a4f19f8eafb6b8bd5288316da32292228c306cc2',
     FLOATING_OVERLAP_PREFIX, floating_overlap_cases, ('--painted-table-headers',)),
    ('floating-table-word-wrap', 'b69afb991ee5fa5d2ca8983aee7597978a1e1e77f5ca3c3266ec383dcb7a5e1a',
     FLOATING_WORD_WRAP_PREFIX, floating_word_wrap_cases, ('--painted-table-headers',)),
    ('floating-table-text-frames', '73b98153e96d25f8cf630eb7b4aa2492689e4c5e2d8491273252364fe17da6c2',
     'word-windows-edge-floating-table-text-frame-', floating_table_text_frame_cases, ('--unclipped-tables',)),
    ('floating-table-default-frame', '605055e1099ce91926835c34fe3ac6734f977cbd0fe48a5584ff1b819957cc88',
     'word-windows-edge-floating-table-default-frame-', floating_table_default_frame_cases, ('--unclipped-tables',)),
    ('floating-table-terminal-marks', '4a9ac48862fb89029417df090f03f30b575c943a6bed38d935924a9f817ee81f',
     'word-windows-edge-floating-line-fit-probe-', floating_table_terminal_mark_cases, ('--unclipped-tables',)),
    ('floating-table-terminal-gap-sweep', 'af31201fd38e9b9596442037e2160dafbc40e861a51d1be8a0296689e6fb113c',
     'word-windows-edge-floating-legacy-gap-sweep-', floating_table_terminal_gap_cases, ('--unclipped-tables',)),
    ('floating-table-terminal-runs', '105a2aff6f9f2ffd6f976fc435d471858615fa2e9fbb120b5f4e8d3ccadb60d2',
     FLOATING_TERMINAL_RUN_PREFIX, floating_terminal_run_cases, ('--unclipped-tables',)),
    ('floating-table-line-endings', 'e5c3d1d04f125aacf6f7819f2146ae5a9c82a725aaf21618853527b3e6a8a9ce',
     FLOATING_LINE_ENDING_PREFIX, floating_line_ending_cases, ('--unclipped-tables',)),
    ('floating-table-authored-tabs', '85638f4667ee2656cf9640430e49ec3d4cf396cae2ddafe57a890a37759872b8',
     FLOATING_TAB_STOP_PREFIX, floating_tab_stop_cases, ('--unclipped-tables',)),
    ('floating-table-multi-tabs', '0f95c547e52025a451f5a7ae4c0f4f8d830427ffa7ce1286177bf3c6fcec826d',
     FLOATING_MULTI_TAB_PREFIX, floating_multi_tab_cases, ('--unclipped-tables', '--without-page-image')),
    ('floating-table-right-tabs', '2206089dcf79b21107d9e18aeaf97746fe2c41065d933359303da9c393f89734',
     RIGHT_FLOAT_TAB_PREFIX, right_float_tab_cases, ('--unclipped-tables', '--without-page-image')),
    ('paragraph-edge-tabs', 'ae6a8a234313e8b6ddb903ad71a9633a9d4e5aa5aa7cc98efd5fc5c06e8081b0',
     PARAGRAPH_EDGE_TAB_PREFIX, paragraph_edge_tab_cases, ('--unclipped-tables', '--without-page-image')),
    ('floating-table-later-tabs', '32d6b62e910bdbf6772e0f5c338241aa902bc342b6e1c79fc29fa029e99f5940',
     LATER_FLOAT_TAB_PREFIX, later_float_cases, ('--unclipped-tables', '--without-page-image')),
)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def pdf_page_sizes(path):
    with pymupdf.open(path) as pdf:
        return [(page.rect.width, page.rect.height) for page in pdf]


class CaptureShare:
    """The captures one of several parallel processes checks.

    Every process walks the same list, and each capture goes to the process
    with the fewest fixtures so far, so they agree without talking.
    """

    def __init__(self, index, count):
        self.index = index
        self.loads = [0] * count
        self.seen = 0
        self.taken = 0

    def takes(self, fixtures):
        owner = self.loads.index(min(self.loads))
        self.loads[owner] += fixtures
        self.seen += 1
        self.taken += owner == self.index
        return owner == self.index


CAPTURE_SHARE = None


def check_capture(capture_path, capture_hash, remaining, output_dir,
                  native_executable, system_fonts, native_options, *,
                  page_size_tolerance=0.0, require_pdf_reading_order=False,
                  compare_vector_shapes=None, project_text_clipping=False,
                  independent_print_layout=False, print_layout_only=False,
                  supplemental_fonts=None):
    if CAPTURE_SHARE is not None and not CAPTURE_SHARE.takes(len(remaining)):
        return
    require(sha256(capture_path.read_bytes()) == capture_hash, f'{capture_path}: Word capture changed')
    require(not print_layout_only or (system_fonts and not project_text_clipping),
            'Print Layout-only captures require system fonts and unclipped extraction')
    failures = []
    fixtures = pages = glyphs = 0
    check_spaced_borders = capture_path.parent.name == 'spaced-table-border-content'
    check_screen = print_layout_only or independent_print_layout or capture_path.parent.name in (
        'inline-page-breaks', 'nested-table-page-breaks', 'nested-table-overflow', 'nested-table-row-heights',
        'nested-table-alignment', 'nested-table-depth', 'nested-table-preferred-widths',
        'nested-table-resize', 'table-cell-border-content', 'nested-table-percent-resize',
        'spaced-table-border-content',
        'nested-autofit-advances', 'nested-autofit-resize', 'nested-autofit-floors',
        'nested-autofit-twip-rounding', 'nested-autofit-parent-save', 'nested-autofit-batch-resize',
        'nested-autofit-insert-then-resize', 'nested-autofit-implicit-frame',
        'nested-autofit-text-content', 'nested-autofit-text-frame',
        'nested-autofit-text-margins', 'nested-autofit-text-indents',
        'nested-autofit-text-resize', 'nested-autofit-text-overflow',
        'nested-autofit-cell-margin-weights', 'nested-autofit-three-column-clamp',
        'nested-autofit-host-first', 'nested-autofit-child-margins',
        'nested-autofit-four-column-margins', 'nested-autofit-two-nested-hosts',
        'nested-fixed-advances', 'nested-fixed-parent-widths', 'nested-fixed-grid-fit', 'nested-fixed-variable-rows',
        'nested-fixed-mixed-widths', 'nested-fixed-percent-limits', 'nested-fixed-minimum-widths',
        'floating-table-breaks', 'floating-table-continuations', 'floating-table-wrap',
        'floating-table-overlap', 'floating-table-word-wrap', 'floating-table-text-frames',
        'floating-table-default-frame', 'floating-table-terminal-marks', 'floating-table-terminal-gap-sweep',
        'floating-table-terminal-runs',
        'floating-table-line-endings',
        'floating-table-authored-tabs',
        'floating-table-multi-tabs',
        'floating-table-right-tabs',
        'paragraph-edge-tabs', 'floating-table-later-tabs',
        'unequal-column-flow', 'aligned-tab-line-edge', 'aligned-tab-outside-line-edge',
        'aligned-long-tab-outside-line-edge',
        'wrapped-aligned-tab-fields', 'wrapped-decimal-tab-fields', 'unbroken-decimal-tab-fields',
        'narrow-latin-brackets',
        'equal-column-authored-right-tabs',
        'equal-column-positional-tabs', 'equal-column-authored-center-decimal-tabs',
        'leading-aligned-tabs', 'tab-anchor-mixed-controls',
        'aligned-tab-leaders', 'tab-leader-variants', 'tab-leader-gap-boundaries',
        'tab-leader-alignment-grid', 'tab-leader-decimal-grid', 'tab-leader-decimal-metrics',
        'textbox-autofit', 'textbox-autofit-presets', 'floating-clear-breaks', 'floating-clear-centered',
    )
    with ZipFile(capture_path) as bundle:
        capture = json.loads(bundle.read('word/capture.json').decode('utf-8-sig'))
        require(capture['product_version'] == WORD_VERSION, 'Incorrect Word version')
        revisions_view = capture.get('revisions_view')
        require(revisions_view in (None, 'final-no-markup', 'original-no-markup'), f'Unsupported Word revision view: {revisions_view}')
        if revisions_view == 'final-no-markup':
            native_options = (*native_options, '--final-view')
        elif revisions_view == 'original-no-markup':
            native_options = (*native_options, '--original-view')
        for original in capture['documents']:
            name = original['name']
            require(name in remaining, f'{name}: unknown or duplicate fixture')
            remaining.remove(name)
            source = FIXTURES / f'{name}.docx'
            require(sha256(source.read_bytes()) == original['input_sha256'],
                    f'{name}: Word measured different DOCX bytes')
            if 'before_fixture' in original:
                before = FIXTURES / f'{original["before_fixture"]}.docx'
                require(sha256(before.read_bytes()) == original['before_input_sha256'],
                        f'{name}: Word edited different DOCX bytes')
            case_dir = output_dir / name
            case_dir.mkdir(parents=True, exist_ok=True)
            page_count = original['page_count']
            if not print_layout_only:
                # Some captures share byte-identical embedded font streams.
                # Always verify the reassembled, unmodified Word PDF below.
                parts = original.get('pdf_parts', [f'{name}.pdf'])
                pdf_bytes = b''.join(bundle.read(f'word/{part}') for part in parts)
                require(sha256(pdf_bytes) == original['pdf_sha256'], f'{name}: Word PDF changed')
                word_pdf = case_dir / 'word.pdf'
                word_pdf.write_bytes(pdf_bytes)
                word = pdf_origins(word_pdf)
                require(word['page_count'] == page_count,
                        f'{name}: Word PDF and Word page counts differ')
            if check_screen:
                metafiles = original['metafiles']
                require([page['page'] for page in metafiles] == list(range(1, page_count + 1)),
                        f'{name}: incomplete Word print layout capture')
                screen = {'page_count': page_count, 'glyphs': []}
                outside_text_clip = [] if project_text_clipping else None
                for page in metafiles:
                    data = bundle.read(f'word/{page["file"]}')
                    require(sha256(data) == page['sha256'], f'{name}: Word drawing changed')
                    screen['glyphs'].extend(emf_glyphs(
                        data, page['page'], original['width_pt'], original['height_pt'],
                        outside_text_clip=outside_text_clip,
                    ))
                if outside_text_clip:
                    # An EMF draw with an out-of-clip origin can still show
                    # part of its ink. The Word PDF identifies which ink
                    # survived, while the EMF supplies the print origins.
                    visible = defaultdict(list)
                    for page, char, x, y in word['glyphs']:
                        visible[page, char].append((x, y))
                    for page, char, x, y in outside_text_clip:
                        if any(abs(x - px) <= .375 and abs(y - py) <= .375
                               for px, py in visible[page, char]):
                            screen['glyphs'].append([page, char, x, y])
            fixtures += 1
            pages += page_count
            glyphs += len((screen if print_layout_only else word)['glyphs'])
            if native_executable is None:
                continue

            native_json = case_dir / 'native.json'
            native_pdf = case_dir / 'native.pdf'
            argv = [str(native_executable), str(source), str(native_json), 'windows']
            if not print_layout_only:
                argv.append(str(native_pdf))
            argv.extend(('--without-formatting-marks', *native_options))
            if not system_fonts:
                fonts_dir = case_dir / 'word-fonts'
                if not fonts_dir.exists():
                    extract_fonts(word_pdf, fonts_dir)
                argv.extend(['--fonts-directory', str(fonts_dir)])
            try:
                environment = None
                if supplemental_fonts is not None:
                    # Only the decoded font directory enters the renderer.
                    # Keep the process environment isolated per document.
                    fonts = supplemental_fonts(name, case_dir)
                    environment = os.environ.copy()
                    existing = environment.get('JADE_OFFICE_FONT_DIR')
                    environment['JADE_OFFICE_FONT_DIR'] = (
                        os.pathsep.join([str(fonts), existing]) if existing else str(fonts)
                    )
                subprocess.run(argv, check=True, timeout=60, env=environment)
                snapshot = json.loads(native_json.read_bytes())
                require(snapshot['input_sha256'] == original['input_sha256'],
                        f'{name}: renderer opened different DOCX bytes')
                if print_layout_only:
                    compare(screen, snapshot, f'{name} Word print layout')
                    continue
                if not system_fonts:
                    require_original_font_programs_registered(fonts_dir, snapshot)
                require(native_pdf.read_bytes() != pdf_bytes, f'{name}: Word self-comparison')
                painted = pdf_origins(native_pdf)
                page_sizes = pdf_page_sizes(word_pdf)
                native_sizes = pdf_page_sizes(native_pdf)
                require(len(page_sizes) == len(native_sizes) and all(
                    abs(word_w - native_w) <= page_size_tolerance
                    and abs(word_h - native_h) <= page_size_tolerance
                    for (word_w, word_h), (native_w, native_h) in zip(page_sizes, native_sizes)
                ),
                        f'{name}: vector PDF page sizes differ from Word')
                # The snapshot stores list labels in a separate collection.
                # Match its complete glyph set by page and origin. The vector
                # PDF also carries the visible reading order.
                if '--unclipped-tables' in native_options:
                    full_word = pdf_origins(word_pdf, unclipped=True)
                    # The PDF sheet clips glyphs outside its physical page.
                    # The screen EMF supplies complete layout in that case.
                    off_page = check_screen and any(
                        not (0 <= x <= page_sizes[page - 1][0] and 0 <= y <= page_sizes[page - 1][1])
                        for page, _, x, y in screen['glyphs']
                    )
                    if not off_page:
                        compare(full_word, snapshot, f'{name} unclipped layout origins')
                    full_painted = pdf_origins(native_pdf, unclipped=True)
                    # Removing clip paths can change extraction order. Compare
                    # those extra glyphs by page and origin, and assert the
                    # printed reading order using the visible projection.
                    compare(full_word, full_painted, f'{name} unclipped vector PDF')
                elif not (independent_print_layout and check_screen):
                    compare(word, snapshot, f'{name} layout origins')
                if check_screen:
                    # Body text and floating content are painted separately.
                    # Preserve every glyph's position and page on both surfaces.
                    compare(screen, snapshot, f'{name} Word print layout')
                if not check_screen or require_pdf_reading_order:
                    assert_pending_pdf_text(word, painted, f'{name} vector PDF')
                compare(word, painted, f'{name} vector PDF')
                if capture_path.parent.name in (
                    'manual-page-breaks', 'inline-page-breaks', 'styled-page-breaks',
                    'table-page-breaks', 'nested-table-page-breaks', 'floating-table-breaks',
                ):
                    # The first baseline after a collapsed gap can move by a dot.
                    # An inline cell break can move text by just 0.024 pt.
                    # Floating tables can paint in a different order, so compare
                    # every visible origin with its multiplicity.
                    expected = Counter(map(tuple, word['glyphs']))
                    actual = Counter(map(tuple, painted['glyphs']))
                    if expected != actual:
                        raise ValueError(
                            f'{name}: exact page-break PDF origins differ, '
                            f'Word {next(iter(expected - actual), None)}, '
                            f'JADE {next(iter(actual - expected), None)}')
                if compare_vector_shapes is not None:
                    compare_vector_shapes(word_pdf, native_pdf, name)
                if name in FLOATING_RULE_CASES or check_spaced_borders:
                    assert_original_vector_borders(
                        word_pdf, native_pdf, name,
                        expected_empty=check_spaced_borders and '-no-rule-' in name,
                    )
            except (ValueError, subprocess.SubprocessError) as error:
                failures.append(str(error))
    require(not remaining, f'Missing Word captures: {sorted(remaining)}')
    require(not failures, '\n'.join(failures))
    print(f'{capture_path.parent.name}: {fixtures} fixtures, {pages} pages, '
          f'{glyphs} glyphs from Word {WORD_VERSION}')


def check_mirrored_table_page_flow(output_dir, native_executable, system_fonts):
    capture = CAPTURE_ROOT / 'mirrored-table-page-flow' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, '8a34cbf3152b973ecdbab1900e73b605f869c74a4c456c46f76f93ef7f04d533',
                  {case[0] for case in mirrored_table_page_variants()},
                  output_dir, native_executable, system_fonts, ('--without-page-image',),
                  page_size_tolerance=.05, independent_print_layout=True,
                  compare_vector_shapes=assert_original_vector_borders)


def check_floating_facing_anchors(output_dir, native_executable, system_fonts):
    from generate_windows_floating_facing_cases import floating_facing_variants

    capture = CAPTURE_ROOT / 'floating-facing-anchor' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, '806fa578882219601f7f503cc567e0e434b5a2ca018af562869cd2969ae73251',
                  {name for name, *_ in floating_facing_variants()}, output_dir, native_executable,
                  system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True, compare_vector_shapes=assert_original_vector_borders)


def check_floating_facing_flow(output_dir, native_executable, system_fonts):
    from generate_windows_floating_facing_flow_cases import (
        floating_facing_edge_variants, floating_facing_flow_variants,
    )

    edge_cases = {name for name, *_ in floating_facing_edge_variants()}

    def check_edge_shapes(word_pdf, native_pdf, name):
        if name in edge_cases:
            assert_original_vector_borders(word_pdf, native_pdf, name)

    capture = CAPTURE_ROOT / 'floating-facing-flow' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, 'f5b5068e3a84a239f391fd5ac645fd100d60180e2320373f921765e7bb222191',
                  edge_cases | {name for name, *_ in floating_facing_flow_variants()},
                  output_dir, native_executable, system_fonts, ('--painted-table-headers',),
                  page_size_tolerance=.05, independent_print_layout=True,
                  compare_vector_shapes=check_edge_shapes)


def check_facing_paragraph_frames(output_dir, native_executable, system_fonts):
    from generate_windows_facing_paragraph_frame_cases import frame_variants

    capture = CAPTURE_ROOT / 'facing-paragraph-frames' / f'word-{WORD_VERSION}.zip'
    check_capture(capture, 'f77b7ef80779e0b4ef65995c8191c25c4aa3d998e09f7c1002215b688e6e0dc1',
                  {name for name, *_ in frame_variants()}, output_dir, native_executable,
                  system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True)


def raster_picture_ink_bounds(pdf, page_number, image_index):
    import numpy

    with pymupdf.open(pdf) as document:
        page = document[page_number]
        image = page.get_image_info(xrefs=True)[image_index]
        mask_ref = next((mask for xref, mask, *_ in page.get_images(full=True)
                         if xref == image['xref']), 0)
        left, top, right, bottom = image['bbox']
        if not mask_ref:
            return left, top, right, bottom
        mask = pymupdf.Pixmap(document, mask_ref)
        pixels = numpy.frombuffer(mask.samples, dtype=numpy.uint8).reshape(mask.height, mask.width)
        rows, columns = numpy.nonzero(pixels)
        require(rows.size > 0, f'{pdf}: picture has a fully transparent mask')
        dx = (right - left) / mask.width
        dy = (bottom - top) / mask.height
        return (left + int(columns.min()) * dx, top + int(rows.min()) * dy,
                left + (int(columns.max()) + 1) * dx, top + (int(rows.max()) + 1) * dy)


def compare_facing_picture_bounds(
    word_pdf, native_pdf, label, *, raster_grid=False, single_picture=False,
    pictures_per_page=1, allow_transparent_padding=False, grid_edge_tolerance=0.0,
    total_pictures=None,
):
    import math
    import pymupdf

    def page_images(path):
        with pymupdf.open(path) as pdf:
            return [[image['bbox'] for image in page.get_image_info()] for page in pdf]

    word_pages = page_images(word_pdf)
    native_pages = page_images(native_pdf)
    require(len(word_pages) == len(native_pages), f'{label}: picture page count changed')
    if single_picture:
        require(sum(map(len, word_pages)) == 1, f'{label}: expected one picture in the Word PDF')
    if total_pictures is not None:
        require(sum(map(len, word_pages)) == total_pictures, f'{label}: unexpected total picture count')
    for page, (word, native) in enumerate(zip(word_pages, native_pages), 1):
        require(len(word) == len(native), f'{label} page {page}: picture count differs from Word')
        if single_picture and not word:
            continue
        if pictures_per_page is not None:
            require(len(word) == pictures_per_page,
                    f'{label} page {page}: expected {pictures_per_page} pictures on both surfaces')
        for index, (expected, actual) in enumerate(zip(word, native), 1):
            lower = upper = expected
            if raster_grid:
                # Fractional origins expand to whole pixels in the native
                # PDF's 96 dpi image layer. A PDF edge within the supplied
                # precision of a grid line can project to either pixel.
                directions = (math.floor, math.floor, math.ceil, math.ceil)
                lower, upper = (
                    tuple(snap((value + offset) / .75) * .75
                          for value, snap in zip(expected, directions))
                    for offset in (-grid_edge_tolerance, grid_edge_tolerance)
                )
            tolerance = .03 if raster_grid else .375

            def fits(bounds):
                return all(lo - tolerance <= value <= hi + tolerance
                           for lo, value, hi in zip(lower, bounds, upper))

            if allow_transparent_padding and not fits(actual):
                # A quarter-turn can expand the raster allocation by a
                # transparent pixel at a grid edge. Compare the painted bounds.
                actual = raster_picture_ink_bounds(native_pdf, page - 1, index - 1)
            snapped = lower if lower == upper else (lower, upper)
            require(fits(actual),
                    f'{label} page {page} picture {index}: bounds {snapped} differ from {actual}')


def check_facing_drawings(output_dir, native_executable, system_fonts):
    from generate_windows_facing_picture_cases import facing_picture_variants
    from generate_windows_facing_textbox_cases import facing_textbox_variants

    for group, digest, variants, shapes in (
        ('facing-pictures', 'dd759aebd2e131747c856a6dcafd389ac56aca8b91748444a3e9cd02c8b5039e',
         facing_picture_variants, compare_facing_picture_bounds),
        ('facing-textboxes', '98c57c9096abf06ffe67bd3f1e022e9136b1e940625dbcc113e657ed7cd9bab8',
         facing_textbox_variants, None),
    ):
        capture = CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip'
        check_capture(capture, digest, {name for name, *_ in variants()}, output_dir, native_executable,
                      system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=shapes)


def compare_picture_text_layer(word_pdf, native_pdf, label, *, pictures=1):
    import pymupdf

    def behind_text(pdf):
        with pymupdf.open(pdf) as document:
            require(len(document) == 1, f'{label}: expected one layer-control page')
            marks = document[0].get_bboxlog()
        images = [(index, pymupdf.Rect(bounds)) for index, (kind, bounds) in enumerate(marks)
                  if kind == 'fill-image']
        require(len(images) == pictures, f'{label}: expected {pictures} layer-control pictures')
        layers = []
        for image_index, image_bounds in images:
            overlapping = [index for index, (kind, bounds) in enumerate(marks)
                           if kind == 'fill-text' and image_bounds.intersects(pymupdf.Rect(bounds))]
            require(overlapping, f'{label}: expected text overlapping the picture')
            after = [index > image_index for index in overlapping]
            require(all(after) or not any(after), f'{label}: overlapping text is split across picture layers')
            layers.append(all(after))
        return layers

    # Image bounds in PDF paint order identify each image in the stack.
    compare_facing_picture_bounds(
        word_pdf, native_pdf, label, raster_grid=True, pictures_per_page=pictures,
    )
    require(behind_text(word_pdf) == behind_text(native_pdf),
            f'{label}: picture paint order differs from Word')


def check_picture_layers(output_dir, native_executable, system_fonts):
    from generate_windows_picture_layer_cases import picture_layer_variants

    check_capture(
        CAPTURE_ROOT / 'drawing-picture-layers' / f'word-{WORD_VERSION}.zip',
        '62b90c64790bc71bc60cba0a9efd61b6c6a50a6665ce7a1896f72db62637413a',
        {name for name, *_ in picture_layer_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        independent_print_layout=True, compare_vector_shapes=compare_picture_text_layer,
    )


def check_picture_stacks(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_picture_stack_cases import picture_stack_variants

    check_capture(
        CAPTURE_ROOT / 'drawing-picture-stacks' / f'word-{WORD_VERSION}.zip',
        '5f829bd3284ad17a8ed050343cd3dfeb681a8a479a763ae59f64b24b90c02536',
        {name for name, *_ in picture_stack_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        independent_print_layout=True,
        compare_vector_shapes=partial(compare_picture_text_layer, pictures=2),
    )



def check_floating_picture_overlap(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_picture_overlap_cases import line_overlap_variants, picture_overlap_variants

    for group, digest, variants in (
        ('floating-picture-overlap', '5acabeca2878d20f3a7a485eab2c5526d13a000bc89331275967dac06f762e46', picture_overlap_variants),
        ('line-anchored-picture-overlap', '61e414b8034e17041f3062a1d53dc91d663739040b2e79e7ecfdc20978e36ef8', line_overlap_variants),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            digest, {name for name, *_ in variants()},
            output_dir, native_executable, system_fonts, ('--without-page-image',),
            page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                          allow_transparent_padding=True, pictures_per_page=2,
                                          grid_edge_tolerance=.01),
        )


def check_behind_text_anchor_pictures(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_behind_picture_cases import behind_text_picture_variants

    check_capture(
        CAPTURE_ROOT / 'behind-text-anchor-pictures' / f'word-{WORD_VERSION}.zip',
        '3411a61da55ff237ec7aa07f39ba92a9da84ab5cd6cc7d823548c491608e8916',
        {name for name, *_ in behind_text_picture_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True),
    )


def check_text_anchored_picture_flow(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_wrapped_picture_flow_cases import wrapped_flow_picture_variants

    check_capture(
        CAPTURE_ROOT / 'text-anchored-picture-flow' / f'word-{WORD_VERSION}.zip',
        '7f04438e3fae7ceb36b3101a9934d25a70c5c125a575061682251b0184a8737e',
        {name for name, *_ in wrapped_flow_picture_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True),
    )




def check_square_picture_wrap_sides(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_square_side_cases import square_side_variants

    check_capture(
        CAPTURE_ROOT / 'square-picture-wrap-sides' / f'word-{WORD_VERSION}.zip',
        '2818a58a6bf7925ae645b7f8360f4c5f84e8b27d79643270c273ee35c19fffb5',
        {name for name, *_ in square_side_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                      allow_transparent_padding=True),
    )


def check_rotated_picture_frames(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_rotated_picture_cases import rotated_picture_variants

    check_capture(
        CAPTURE_ROOT / 'rotated-picture-frames' / f'word-{WORD_VERSION}.zip',
        '410ada55635994a5285ee4865aa60196381467029d9907ec4ba7fd35c0fc761b',
        {name for name, *_ in rotated_picture_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                      allow_transparent_padding=True),
    )



def check_rotated_picture_alignment(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_rotated_alignment_cases import rotated_alignment_variants

    check_capture(
        CAPTURE_ROOT / 'rotated-picture-alignment' / f'word-{WORD_VERSION}.zip',
        '5babb84a59c6428808951a209ac243c9132e525ebcaec71cc6ddc54395387f7a',
        {case.name for case in rotated_alignment_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                      allow_transparent_padding=True),
    )


def check_contour_anchored_pictures(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_contour_picture_cases import contour_picture_variants

    check_capture(
        CAPTURE_ROOT / 'contour-anchored-pictures' / f'word-{WORD_VERSION}.zip',
        '96eddb82c9f4823289b7e51900b847a4419bad729fa3998a8b06b8ed6d2fd93f',
        {name for name, *_ in contour_picture_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True),
    )


def check_contour_text_segments(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_concave_picture_cases import concave_picture_variants
    from generate_windows_contour_side_gap_cases import contour_side_gap_variants

    for group, digest, variants in (
        ('picture-contour-side-gaps', 'a441bace7a7caed85ff2fa85ee7c28aef617b900350ea5776ca045ae94c7f884',
         contour_side_gap_variants),
        ('concave-picture-contours', '5dbd8ed06b0a02f3a0abe91e4c8b08e95925786aeb8b8b42c273994d8c27ab40',
         concave_picture_variants),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            digest, {name for name, *_ in variants()},
            output_dir, native_executable, system_fonts, ('--without-page-image',),
            page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True),
        )


def check_modern_contour_pictures(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_modern_contour_cases import modern_contour_variants

    check_capture(
        CAPTURE_ROOT / 'modern-picture-contours' / f'word-{WORD_VERSION}.zip',
        '709a8ca9aed9cb1b3126f59d00007f2020e98afe2187d9298d9ea3d47426bd66',
        {name for name, *_ in modern_contour_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True),
    )




def check_contour_picture_wrap_sides(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_contour_side_cases import contour_side_variants, legacy_contour_edge_variants

    check_capture(
        CAPTURE_ROOT / 'contour-picture-wrap-sides' / f'word-{WORD_VERSION}.zip',
        '6f43d6eb6cb0a3129ff36459b1f99c0d8cd2d4775cbe9577a966f4b03548e92c',
        {name for name, *_ in contour_side_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                      allow_transparent_padding=True),
    )

    check_capture(
        CAPTURE_ROOT / 'legacy-contour-left-edge' / f'word-{WORD_VERSION}.zip',
        '74fcd98a90c7d539204d809070760f32ad67ac16bfbb9f021c2071145043b62c',
        {name for name, *_ in legacy_contour_edge_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                      allow_transparent_padding=True),
    )




def check_contour_picture_distances(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_contour_distance_cases import contour_distance_variants

    check_capture(
        CAPTURE_ROOT / 'contour-picture-distances' / f'word-{WORD_VERSION}.zip',
        '315946b5d292a94bfd8efc0fe31ea587fdb9fddbd5d14fbb89ab7f6689cc6eb5',
        {name for name, *_ in contour_distance_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                      allow_transparent_padding=True),
    )


def check_horizontal_contour_distances(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_horizontal_contour_cases import horizontal_contour_variants

    check_capture(
        CAPTURE_ROOT / 'contour-horizontal' / f'word-{WORD_VERSION}.zip',
        'b17893ae14c6d4fdc71944e6dd493afbf6fc416488f73d308962df6572aaf0c8',
        {name for name, *_ in horizontal_contour_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                      allow_transparent_padding=True),
    )


def check_rotated_picture_contours(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_rotated_contour_cases import rotated_contour_variants

    check_capture(
        CAPTURE_ROOT / 'rotated-picture-contours' / f'word-{WORD_VERSION}.zip',
        '9208bf9538f3e57ff4f38b1ce4c1dfa4fec3774909b97e928eba6de655b0047d',
        {name for name, *_ in rotated_contour_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                      allow_transparent_padding=True),
    )


def check_picture_distance_precedence(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_picture_distance_precedence_cases import wrap_distance_variants

    archives = {
        'contour-override': 'ba528a64264040cd4debfcb08e0764b761a40a152d83b2fe4095b9792e2299e1',
        'square-override': '8fd739f541a1017e83d185b0ccd4d749fb7bd7b05934b5b439fd8044202182c0',
        'contour-no-anchor': 'a531cf4023b218c5715d1c733951109ee9d3a92cf2fde0eea4d32f319f99e3a9',
        'vertical-override': 'db7da15dfe3454e1c11fe14d8bca49069ea20a4c4db899b5d75ff044a6b8692e',
    }
    for group, digest in archives.items():
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            digest, {name for cohort, name, *_ in wrap_distance_variants() if cohort == group},
            output_dir, native_executable, system_fonts, ('--without-page-image',),
            page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                          allow_transparent_padding=True),
        )


def compare_wrapping_shape_bounds(word_pdf, native_pdf, name):
    color = (98 / 255, 191 / 255, 162 / 255)

    def shape_bounds(path):
        with pymupdf.open(path) as document:
            return [
                (page.number, tuple(drawing['rect']))
                for page in document for drawing in page.get_drawings()
                if drawing.get('fill')
                and len(drawing['fill']) == len(color)
                and all(abs(actual - expected) <= .002
                        for actual, expected in zip(drawing['fill'], color))
            ]

    word = shape_bounds(word_pdf)
    native = shape_bounds(native_pdf)
    require(len(word) == len(native) == 1, f'{name}: expected one filled shape in each PDF')
    (word_page, word_bounds), (native_page, native_bounds) = word[0], native[0]
    require(word_page == native_page and all(
        abs(actual - expected) <= .05 for actual, expected in zip(native_bounds, word_bounds)
    ), f'{name}: Word shape {word[0]} differs from native shape {native[0]}')


def check_shape_wrap_distances(output_dir, native_executable, system_fonts):
    from generate_windows_shape_wrap_distance_cases import (
        shape_wrap_control_variants, shape_wrap_precedence_variants, shape_contour_vertical_variants,
    )

    captures = (
        ('shape-wrap-anchor-distances', shape_wrap_control_variants,
         '0c17d0ef3fd778775782d649a0c6f61ca8e6bb0e7e4dab3a426ff6689610e458'),
        ('shape-wrap-distance-precedence', shape_wrap_precedence_variants,
         'a360a5b56fff5af1320a9260bb099320d3248e060c2837e8ba2623de08c92276'),
        ('shape-contour-vertical', shape_contour_vertical_variants,
         'ed5ec55bb3d803c677be21701e62ecb34121fa831a197e84cacb29fa3f80807d'),
    )
    for group, variants, digest in captures:
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants()}, output_dir, native_executable, system_fonts,
            ('--without-page-image',), page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=compare_wrapping_shape_bounds,
        )


def check_shape_contour_contacts(output_dir, native_executable, system_fonts):
    from generate_windows_shape_wrap_distance_cases import (
        shape_contour_contact_variants, shape_wrap_compat12_variants,
    )

    for group, variants, digest in (
        ('shape-contour-edge', shape_contour_contact_variants,
         '9f58281705e2a2d197e9791a1a46f3294329259f503f2c240a682307b0b7be58'),
        ('shape-wrap-compat12', shape_wrap_compat12_variants,
         '3461acb699f32e7f1e20349afa6fff653ccadaf1ecd1e4de4c84da78dc13efd1'),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants()}, output_dir, native_executable, system_fonts,
            ('--without-page-image',), page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=compare_wrapping_shape_bounds,
        )


def compare_mixed_drawing_bounds(word_pdf, native_pdf, name):
    colors = {'teal': (98, 191, 162), 'orange': (185, 99, 67)}

    def painted_objects(path):
        with pymupdf.open(path) as pdf:
            objects = []
            for page in pdf:
                objects.extend((page.number, 'picture', ()) for _ in page.get_image_info())
                for drawing in page.get_drawings():
                    fill = drawing.get('fill')
                    if not fill or len(fill) != 3:
                        continue
                    for label, color in colors.items():
                        if all(abs(actual - expected / 255) <= .002
                               for actual, expected in zip(fill, color)):
                            objects.append((page.number, label, tuple(drawing['rect'])))
            return sorted(objects)

    word = painted_objects(word_pdf)
    native = painted_objects(native_pdf)
    require(len(word) == len(native) == 2, f'{name}: expected two drawings, Word {word}, native {native}')
    pictures = sum(label == 'picture' for _, label, _ in word)
    if pictures:
        compare_facing_picture_bounds(
            word_pdf, native_pdf, name, raster_grid=True, pictures_per_page=pictures,
            allow_transparent_padding=True, grid_edge_tolerance=.06,
        )
    for expected, actual in zip(word, native):
        require(
            expected[:2] == actual[:2]
            and all(abs(a - b) <= .035 for a, b in zip(expected[2], actual[2])),
            f'{name}: Word drawing {expected} differs from native {actual}',
        )


def check_picture_overlap_layer_flags(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_drawing_overlap_cases import cross_layer_picture_overlap_variants

    check_capture(
        CAPTURE_ROOT / 'picture-overlap-layer-flags' / f'word-{WORD_VERSION}.zip',
        '4315ffa61de846f7d7515f07e9d01f76a22b14235d29a4737e72b32b7fa7c32a',
        {name for name, *_ in cross_layer_picture_overlap_variants()}, output_dir, native_executable,
        system_fonts, ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_three_picture_overlaps(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_mixed_drawing_overlap_cases import three_picture_overlap_variants

    check_capture(
        CAPTURE_ROOT / 'three-picture-overlap' / f'word-{WORD_VERSION}.zip',
        'ff1f6a1ae29c5507d9faeb458554436d5f74962c04c778ec68cc1b15c984bb66',
        {name for name, *_ in three_picture_overlap_variants()}, output_dir, native_executable,
        system_fonts, ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, pictures_per_page=3,
                                      allow_transparent_padding=True, grid_edge_tolerance=.06),
    )


def check_overlap_boundaries(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_overlap_boundary_cases import (
        three_picture_mixed_wrap_variants, vertical_drawing_contact_variants, wrapped_behind_text_variants,
    )

    three_pictures = partial(compare_facing_picture_bounds, raster_grid=True, pictures_per_page=3,
                             allow_transparent_padding=True, grid_edge_tolerance=.06)
    for group, digest, variants, geometry in (
        ('wrapped-behind-text', 'c0d9b268b9798242c44eede200f77eacdc894a052f0b57fc6accf224cd848fb8',
         wrapped_behind_text_variants(), compare_mixed_drawing_bounds),
        ('vertical-drawing-contact', '5cd57d0c999afccd145e776f4a86834571ea55df7c5fc57f3ec087d76ba48b65',
         vertical_drawing_contact_variants(), compare_mixed_drawing_bounds),
        ('three-picture-mixed-wrap-controls', '9ac74f6a84c474167c3a94645f367db1b3da2f4e65dfb204b2cbf04648f422ac',
         three_picture_mixed_wrap_variants(), three_pictures),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants}, output_dir, native_executable,
            system_fonts, ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True, compare_vector_shapes=geometry,
        )


def check_fixed_top_bottom_lookahead(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_overlap_boundary_cases import (
        fixed_top_bottom_pair_variants, fixed_top_bottom_single_variants, three_picture_fixed_top_bottom_variants,
    )

    pictures = partial(compare_facing_picture_bounds, raster_grid=True,
                       allow_transparent_padding=True, grid_edge_tolerance=.06)
    for group, digest, variants, geometry in (
        ('fixed-top-bottom-lookahead-pairs', '6ca548a3f5692327cd1233f0301aeb6c10307300096ca5555d16e3bacf7e7e3d',
         fixed_top_bottom_pair_variants(), compare_mixed_drawing_bounds),
        ('fixed-top-bottom-lookahead-single', 'ad1644d9944de91829fa10eb84833d2447de9226a4adb0ebb5780c6a3cb84c26',
         fixed_top_bottom_single_variants(), partial(pictures, pictures_per_page=1)),
        ('three-picture-fixed-top-bottom', 'adf4b7a5ac63f54c33c63ad5edb4d9fe9bcab7b712225582c20275d599182954',
         three_picture_fixed_top_bottom_variants(), partial(pictures, pictures_per_page=3)),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants}, output_dir, native_executable,
            system_fonts, ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True, compare_vector_shapes=geometry,
        )


def check_fixed_top_bottom_references(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_overlap_boundary_cases import (
        fixed_top_bottom_legacy_auto_variants, fixed_top_bottom_reference_variants,
    )

    one_picture = partial(compare_facing_picture_bounds, raster_grid=True, pictures_per_page=1,
                          allow_transparent_padding=True, grid_edge_tolerance=.06)
    for group, digest, variants, geometry in (
        ('fixed-top-bottom-reference', '530be86830503c71bd0b7d2eaec5cc055333b20014a8382652ee5d401d5dd5b7',
         fixed_top_bottom_reference_variants(), compare_mixed_drawing_bounds),
        ('fixed-top-bottom-legacy-single', '2fdd211193b089057a1bf7e4dace92013fe24c3c0e1e96e11e4a571e1d5cf75f',
         fixed_top_bottom_legacy_auto_variants(), one_picture),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants}, output_dir, native_executable,
            system_fonts, ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True, compare_vector_shapes=geometry,
        )


def check_fixed_picture_flow_controls(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_float_flow_cases import fixed_picture_flow_control_variants

    check_capture(
        CAPTURE_ROOT / 'fixed-top-bottom-flow-controls' / f'word-{WORD_VERSION}.zip',
        '5fb35354633715790aa8c5b981f87c747eb2d27f0b3869905dc01723cc97f05b',
        {name for name, *_ in fixed_picture_flow_control_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                      allow_transparent_padding=True, grid_edge_tolerance=.06),
    )


def check_fixed_picture_explicit_flow(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_float_flow_cases import (
        fixed_picture_column_span_variants, fixed_picture_explicit_flow_variants,
    )

    check_capture(
        CAPTURE_ROOT / 'fixed-top-bottom-explicit-flow' / f'word-{WORD_VERSION}.zip',
        '55693e5d0a46d0bbe356197a52bd7aefc9f7a11e7212e9dc95b4cf44dbc05cd3',
        {name for name, *_ in (*fixed_picture_explicit_flow_variants(), *fixed_picture_column_span_variants())},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                      allow_transparent_padding=True, grid_edge_tolerance=.06),
    )


def check_fixed_picture_automatic_flow(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_float_flow_cases import fixed_picture_page_fit_variants, fixed_picture_page_height_variants

    check_capture(
        CAPTURE_ROOT / 'fixed-top-bottom-automatic-page-flow' / f'word-{WORD_VERSION}.zip',
        '8257b5412e02588549fd11d64d4df60cbb56a953f8c75c11cb12b81e589b0328',
        {name for name, *_ in (*fixed_picture_page_fit_variants(), *fixed_picture_page_height_variants())},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                      allow_transparent_padding=True, grid_edge_tolerance=.06),
    )


def check_fixed_picture_break_anchor_order(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_float_flow_cases import fixed_picture_break_anchor_order_variants

    check_capture(
        CAPTURE_ROOT / 'fixed-top-bottom-break-anchor-order' / f'word-{WORD_VERSION}.zip',
        'b6b70c4763324f0daa9ec5585df063085f937eec2b6d963c3d4109bb85712242',
        {name for name, _ in fixed_picture_break_anchor_order_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                      allow_transparent_padding=True, grid_edge_tolerance=.06),
    )


def check_fixed_picture_break_sequences(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_float_flow_cases import (
        fixed_picture_combined_break_run_variants, fixed_picture_consecutive_page_break_variants,
    )

    groups = (
        ('fixed-top-bottom-combined-break-run',
         '0078977af04c175c7d3022256936779883f0a4e5ec5974b3dbeb38859fa476b0',
         fixed_picture_combined_break_run_variants()),
        ('fixed-top-bottom-consecutive-page-breaks',
         'd2b1c7545c1d30500e0f125216759d316ce4b494522dc76250b0ddfb1b94958f',
         fixed_picture_consecutive_page_break_variants()),
    )
    for group, digest, variants in groups:
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants}, output_dir, native_executable, system_fonts,
            ('--without-page-image',), page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                          allow_transparent_padding=True, grid_edge_tolerance=.06),
        )


def check_fixed_picture_page_then_column(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_float_flow_cases import fixed_picture_page_then_column_variants

    check_capture(
        CAPTURE_ROOT / 'fixed-top-bottom-page-then-column' / f'word-{WORD_VERSION}.zip',
        '27bf1252698aa7a5b984100e79723dfddf27ff779375a9235fdbb0914186c9f2',
        {name for name, *_ in fixed_picture_page_then_column_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                      allow_transparent_padding=True, grid_edge_tolerance=.06),
    )


def check_fixed_picture_column_page_flow(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_float_flow_cases import (
        fixed_picture_column_page_flow_variants, fixed_picture_last_column_break_variants,
    )

    check_capture(
        CAPTURE_ROOT / 'fixed-top-bottom-column-page-flow' / f'word-{WORD_VERSION}.zip',
        'e097a80b74abe3de7fdbed61d200e2951ae1199d5a1cd512d19828521f685b2b',
        {name for name, *_ in (*fixed_picture_column_page_flow_variants(), *fixed_picture_last_column_break_variants())},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                      allow_transparent_padding=True, grid_edge_tolerance=.06),
    )


def check_fixed_picture_leading_column_positions(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_float_flow_cases import (
        fixed_picture_column_relative_flow_variants, fixed_picture_same_run_column_flow_variants,
        fixed_picture_three_column_flow_variants,
    )

    groups = (
        ('fixed-top-bottom-leading-column-controls', '4c93aba03815cd8c44eceb2f64dc7cc48df62585e00e2b28630b1d76e7053f47',
         (*fixed_picture_same_run_column_flow_variants(), *fixed_picture_three_column_flow_variants())),
        ('fixed-top-bottom-leading-column-relative', '1c055402fbbd2484bb56a7fb0ef8ed38982657ce8f51342480e022c62af441e9', fixed_picture_column_relative_flow_variants()),
    )
    for group, digest, variants in groups:
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            digest, {name for name, *_ in variants},
            output_dir, native_executable, system_fonts, ('--without-page-image',),
            page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                          allow_transparent_padding=True, grid_edge_tolerance=.06),
        )


def check_fixed_picture_legacy_column_positions(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_float_flow_cases import fixed_picture_legacy_column_relative_flow_variants

    check_capture(
        CAPTURE_ROOT / 'fixed-top-bottom-leading-column-relative-legacy' / f'word-{WORD_VERSION}.zip',
        'e6ef1e0f4cfa6b9280156dbd23a3eb8fdc99c73e29ae7cb653433a76097c95e3',
        {name for name, *_ in fixed_picture_legacy_column_relative_flow_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                      allow_transparent_padding=True, grid_edge_tolerance=.06),
    )


def check_fixed_picture_column_section_controls(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_column_section_cases import mirrored_variants, unequal_variants

    groups = (
        ('fixed-column-unequal-sections', '01bfb3857aa9b0b36026445f7d053f2a8c0238e880d267af5a6204f557a58133', unequal_variants()),
        ('fixed-column-mirrored-sections', '29e3faa28c45168330e86acfddb60a092d73be218fd6305339c638c1d7ee77eb', mirrored_variants()),
    )
    for group, digest, cases in groups:
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            digest, {seed + '-' + kind for kind, _, seed in cases},
            output_dir, native_executable, system_fonts, ('--without-page-image',),
            page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                          allow_transparent_padding=True, grid_edge_tolerance=.06),
        )


def check_fixed_picture_continuous_sections(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_column_section_cases import continuous_variants, opening_variants

    groups = (
        ('fixed-column-continuous-sections', '1c0572109eed70db34bdb38e3fb0aaf5d2579e4f374de127a1520f9137ae92cd',
         {seed + '-' + kind for kind, _, seed in continuous_variants()}),
        ('fixed-column-section-opening', '6b314d3bc5e8bc2140390c9e9b3b90a2d97fa4cd485af312642a802e4efd2e54',
         {'word-windows-continuous-drawing-' + ending for ending, *_ in opening_variants()}),
    )
    for group, digest, names in groups:
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            digest, names,
            output_dir, native_executable, system_fonts, ('--without-page-image',),
            page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                          allow_transparent_padding=True, grid_edge_tolerance=.06),
        )


def check_fixed_picture_continuous_page_fit(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_column_section_cases import fit_variants, overflow_variants

    groups = (
        ('fixed-column-section-fit', '41d4be066fa69b986368d433931556ad9bc5c2df19147d882613d4e9c97c1eca', fit_variants()),
        ('fixed-column-section-overflow', 'ea31b240a739fbe1a6ba745d05df3e2561805106e0c9dd162a9ec37edeeb38ed', overflow_variants()),
    )
    for group, digest, variants in groups:
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            digest, {'word-windows-continuous-drawing-' + suffix for suffix, *_ in variants},
            output_dir, native_executable, system_fonts, ('--without-page-image',),
            page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                          allow_transparent_padding=True, grid_edge_tolerance=.06),
        )


def check_fixed_picture_terminal_overflow(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_fixed_column_section_cases import terminal_overflow_variants

    check_capture(
        CAPTURE_ROOT / 'fixed-column-overflow-terminal' / f'word-{WORD_VERSION}.zip',
        'a38d97bb959d7315381230afea7c11d67a41d10128280ad6f06e957c41ebb365',
        {name for name, _ in terminal_overflow_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                                      allow_transparent_padding=True, grid_edge_tolerance=.06),
    )


def check_continuous_picture_pairs(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_continuous_picture_pairs import same_anchor_variants

    check_capture(
        CAPTURE_ROOT / 'continuous-picture-pair-same-anchor' / f'word-{WORD_VERSION}.zip',
        'e1814f24e4edfcdeb17340ead84a3f30b067b525656ffdfb82e5f83f282e7aa2',
        {name for name, *_ in same_anchor_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                      pictures_per_page=2, allow_transparent_padding=True, grid_edge_tolerance=.06),
    )


def check_continuous_separate_picture_anchors(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_continuous_picture_pairs import chained_band_variants, separate_anchors_variants

    groups = (
        ('continuous-picture-pair-separate-anchors', 'd4ea9e87888daedcf4255785367165f20fa5b1ff975d51608b254bfe1e108b0b',
         separate_anchors_variants()),
        ('continuous-picture-pair-chained-bands', '648ed7de02c13255c3e30995ae497d794f89de68d3238e753d725e4f4f8240f7', chained_band_variants()),
    )
    for group, digest, cases in groups:
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            digest, {name for name, *_ in cases},
            output_dir, native_executable, system_fonts, ('--without-page-image',),
            page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, pictures_per_page=2,
                                          allow_transparent_padding=True, grid_edge_tolerance=.06),
        )


def check_continuous_picture_bridges(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_continuous_picture_pairs import bridge_variants, short_bridge_variants

    groups = (
        ('continuous-picture-pair-bridge-column', 'cd9e18bad3bfffde68568d17c8a87209ee7dae1a55c3bbd86f1d18dc03562120',
         bridge_variants('column'), 2),
        ('continuous-picture-pair-bridge-page', 'ba74d52bd64c7a8ffc64b7a982da4bbab66aeb805cd73f98d5adb29efae2d6db',
         bridge_variants('page'), 1),
        ('continuous-pair-short-bridge', 'cd4d7bb272b77e56ac3a1c6fbf3e0fdfc8d2d8187b9dc431170ce704f0951955', short_bridge_variants(), None),
    )
    for group, digest, cases, pictures_per_page in groups:
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            digest, {name for name, *_ in cases},
            output_dir, native_executable, system_fonts, ('--without-page-image',),
            page_size_tolerance=.05, independent_print_layout=True,
            compare_vector_shapes=partial(
                compare_facing_picture_bounds, raster_grid=True, pictures_per_page=pictures_per_page,
                total_pictures=2, allow_transparent_padding=True, grid_edge_tolerance=.06,
            ),
        )


def check_continuous_text_break_capture(
    group, digest, cases, output_dir, native_executable, system_fonts, *, total_pictures=2,
):
    from functools import partial

    check_capture(
        CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
        digest, {name for name, *_ in cases},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(
            compare_facing_picture_bounds, raster_grid=True, pictures_per_page=None, total_pictures=total_pictures,
            allow_transparent_padding=True, grid_edge_tolerance=.06,
        ),
    )


def check_continuous_text_page_controls(output_dir, native_executable, system_fonts):
    from generate_windows_continuous_text_break_cases import page_control_variants

    check_continuous_text_break_capture(
        'continuous-text-page-controls', '32cc74552376b44da63c116e1ec8ef399c92131d4476fe3eb647d102b4c9b3f4',
        page_control_variants(), output_dir, native_executable, system_fonts,
    )


def check_continuous_text_column_breaks(output_dir, native_executable, system_fonts):
    from generate_windows_continuous_text_break_cases import short_text_column_variants, variants

    for group, digest, cases in (
        ('continuous-text-column-breaks', '7a10ca6db37110116cf79d1c113ae066404a46df712ed396d14d362b7de528d2', variants('column')),
        ('continuous-text-column-short', '7e1212a15cd156d96cc5c3a295d952cc0c8384c3b78fff4dfc30a88f594e446a', short_text_column_variants()),
    ):
        check_continuous_text_break_capture(group, digest, cases, output_dir, native_executable, system_fonts)


def check_continuous_text_page_wrap(output_dir, native_executable, system_fonts):
    from generate_windows_continuous_text_break_cases import (
        page_then_column_variants, page_variant_cases, page_wrap_variants,
    )

    for group, digest, cases in (
        ('continuous-text-page-wrap', '9984e08bb9f52b99ff9a9bf9a1843ac7cf6a9b24d4699e16cadd746c1d5a4313', page_wrap_variants()),
        ('continuous-text-page-consecutive', '88a890e8e8c24440ca079dd9034b38ec0d7f7aa01127017b0afe870746ff891d', page_variant_cases('consecutive')),
        ('continuous-text-page-legacy', '0712182861f08830dfe55b47720815f28e28d721b7ecd67d1b104dddf85471bc', page_variant_cases('legacy')),
        ('continuous-text-page-then-column', '1b51b744ef0f991d100ec43aa9e8d30ff36c72221960dfb17074d31982bfc460', page_then_column_variants()),
    ):
        check_continuous_text_break_capture(group, digest, cases, output_dir, native_executable, system_fonts)


def check_continuous_short_page_controls(output_dir, native_executable, system_fonts):
    from generate_windows_continuous_text_break_cases import short_text_page_variants

    check_continuous_text_break_capture(
        'continuous-text-page-short-controls', 'ea96e2e3db772f0d4a091fa12b5e8bae09291a0b01b125f36534c095113aa936',
        short_text_page_variants((216, 238)), output_dir, native_executable, system_fonts,
    )


def check_continuous_short_page_column_flow(output_dir, native_executable, system_fonts):
    from generate_windows_continuous_text_break_cases import short_text_page_variants

    check_continuous_text_break_capture(
        'continuous-text-page-short-column-flow', '9af721ea1ea2db287a5602fa724a95c418aa7f92b19398b1609b476c8b812b7c',
        short_text_page_variants((196, 204, 210)), output_dir, native_executable, system_fonts,
    )


def check_continuous_short_page_column_overflow(output_dir, native_executable, system_fonts):
    from generate_windows_continuous_text_break_cases import short_text_page_variants

    for group, digest, widths in (
        ('continuous-text-page-short-column-overflow', '1c036fdb2b5864ce22ad06f37c9c2a2d0163b3e631fccac21049c3d873a7e131', 'equal'),
        ('continuous-text-page-short-column-overflow-unequal', '2c669ecc4aba533b63e4a7299c5741df2d6aa44c69f8e8eb650d0939e0cb3a34', 'unequal'),
    ):
        check_continuous_text_break_capture(
            group, digest, short_text_page_variants((182,), widths),
            output_dir, native_executable, system_fonts, total_pictures=1,
        )


def check_continuous_short_page_boundaries(output_dir, native_executable, system_fonts):
    from generate_windows_continuous_text_break_cases import short_text_page_boundary_variants

    check_continuous_text_break_capture(
        'continuous-text-page-short-boundaries', '861f8ce983cfc104f3b1a12c244f271386aace649ac05e4e586725f1d8dfc6b6',
        short_text_page_boundary_variants(), output_dir, native_executable, system_fonts,
    )


def check_three_column_text_page_controls(output_dir, native_executable, system_fonts):
    from generate_windows_three_column_text_page_cases import control_variants

    for group, digest, clipped in (
        ('three-column-text-page-controls', '872431c1dbbffd2573048ebd9c17ca2a70649c5a8d0a27cc2ca0aa0ad0bd70e8', False),
        ('three-column-text-page-clipped-controls', 'd4d28526757e6af25860ef9f47a3a0b1fc4daa1e4760afc72ec15fdd844b3888', True),
    ):
        check_continuous_text_break_capture(
            group, digest, control_variants(clipped), output_dir, native_executable, system_fonts,
            total_pictures=1 if clipped else 2,
        )


def check_three_column_text_page_fit(output_dir, native_executable, system_fonts):
    from generate_windows_three_column_text_page_cases import fit_variants

    for group, digest, clipped in (
        ('three-column-text-page-fit', 'a3b224a5871221cc3830e876544049ec409b47566dd4f5f7aa156f6ddac065e4', False),
        ('three-column-text-page-clipped-fit', 'adbbbf04bd9562eb1c9f41dc689e4367e2ad85eb609f1378a64b089a04ab7530', True),
    ):
        check_continuous_text_break_capture(
            group, digest, fit_variants(clipped), output_dir, native_executable, system_fonts,
            total_pictures=1 if clipped else 2,
        )


def check_three_column_text_page_final_column(output_dir, native_executable, system_fonts):
    from generate_windows_three_column_text_page_cases import final_column_variants

    check_continuous_text_break_capture(
        'three-column-text-page-final-column', 'd300a031b8dcee631843546e54877edd9a52c2a179938578ca902c0cf0081a2f',
        final_column_variants(), output_dir, native_executable, system_fonts,
    )


def check_page_break_drawing_pair_controls(output_dir, native_executable, system_fonts):
    from generate_windows_page_break_drawing_pairs import anchor_control_variants, pair_variants

    for group, digest, cases in (
        ('page-break-drawing-pairs', '934e64a9f24ea034b5f31872af34237828aa6286f6a25a9fad9a519b13fb8b58', pair_variants()),
        ('page-break-drawing-anchor-controls', '1a883f5fe4c724e4cf57a0bdcc2acaa148bad59d5add04e6b05bb6d93f93a45b', anchor_control_variants()),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts, total_pictures=3,
        )


def check_page_break_drawing_anchor_columns(output_dir, native_executable, system_fonts):
    from generate_windows_page_break_drawing_pairs import anchor_across_page_variants, anchor_column_fit_variants

    for group, digest, cases in (
        ('page-break-drawing-anchor-column-fit', 'cb9b70abfb210dfd859a5c07bad2e643072bd92cc055e3a1f85ccb9bb317904f', anchor_column_fit_variants()),
        ('page-break-drawing-anchor-across-page', 'b26180282d54411e4e79c8e899bea86e2403d99cb3b5bb237a4ff05074665806', anchor_across_page_variants()),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts, total_pictures=3,
        )


def check_page_break_drawing_anchor_short_pages(output_dir, native_executable, system_fonts):
    from generate_windows_page_break_drawing_pairs import anchor_variants

    check_continuous_text_break_capture(
        'page-break-drawing-anchor-short-pages', '9e6fe8b193b628eb34abb79995c9c9beebe10567ac957a43827356d7fd0f333f',
        anchor_variants((182,)), output_dir, native_executable, system_fonts, total_pictures=2,
    )


def check_paired_fixed_anchor_height_controls(output_dir, native_executable, system_fonts):
    from generate_windows_paired_fixed_anchor_cases import height_control_variants

    check_continuous_text_break_capture(
        'paired-fixed-anchor-height-controls', '0a07fca3973d4f137ff757decedead8b40114f9e51b2e3f923c38933aaad90e2',
        height_control_variants(), output_dir, native_executable, system_fonts,
        total_pictures=3,
    )


def check_paired_fixed_anchor_paper_edge(output_dir, native_executable, system_fonts):
    from generate_windows_paired_fixed_anchor_cases import paper_edge_variants

    check_continuous_text_break_capture(
        'paired-fixed-anchor-paper-edge', 'f617cf3b4a99539789f4f4788ea39bb8e84b7f2f3504f6669c14a04ccb4533ed',
        paper_edge_variants(), output_dir, native_executable, system_fonts,
        total_pictures=2,
    )


def check_raster_paper_edge_controls(output_dir, native_executable, system_fonts):
    from generate_windows_raster_paper_edge_cases import paper_edge_controls

    check_continuous_text_break_capture(
        'raster-paper-edge-controls', '7047c23bd78c538d97170662f70e1424d1ffccd64f40f7506eeab9ed008a7146',
        paper_edge_controls(), output_dir, native_executable, system_fonts,
        total_pictures=None,
    )


def check_raster_paper_edge_contacts(output_dir, native_executable, system_fonts):
    from generate_windows_raster_paper_edge_cases import paper_edge_contacts

    check_continuous_text_break_capture(
        'raster-paper-edge-contact', '338a304ba36dbf418520aa67eb4d77ea5f7f84648c31d6207c52d9d2c149c58b',
        paper_edge_contacts(), output_dir, native_executable, system_fonts,
        total_pictures=1,
    )


def check_paired_fixed_anchor_no_overlap(output_dir, native_executable, system_fonts):
    from generate_windows_paired_fixed_anchor_cases import (
        no_overlap_variants, overlap_neighbor_variants, overlap_order_variants,
    )

    for group, digest, cases, pictures in (
        ('paired-fixed-anchor-no-overlap', '948cecd3d5694063dfd2a1c70ba247b6b7176923d40e7da8895b9696dfe88529', no_overlap_variants(), 2),
        ('paired-fixed-anchor-overlap-neighbors', '126b607b29a7b2645657eb1151ab553a876cd261719f9f83094ea44541595878', overlap_neighbor_variants(), 3),
        ('paired-fixed-anchor-overlap-order', 'e2aa89dadb90faad37d86f2f8dd7b430e2db049fb0eb0fb96ff56c7814018ef3', overlap_order_variants(), 3),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts,
            total_pictures=pictures,
        )


def check_paired_fixed_anchor_horizontal_references(output_dir, native_executable, system_fonts):
    from generate_windows_paired_fixed_anchor_cases import (
        horizontal_boundary_variants, horizontal_reference_variants, horizontal_span_variants,
    )

    for group, digest, cases in (
        ('paired-fixed-anchor-horizontal-reference', '3c260a61827ce48937c8134f8cfeb4ed04afdf5fea609a0459d1c9641d391b4b', horizontal_reference_variants()),
        ('paired-fixed-anchor-horizontal-boundaries', 'f308b3e0a012a30ee9cec526a794b707c97925b590829b79657bace7ce99f01e', horizontal_boundary_variants()),
        ('paired-fixed-anchor-horizontal-spans', 'b7c811534aa992c48da7f343a4d42f767a365b1db5742a7e2bd909dc0d27faad', horizontal_span_variants()),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts,
            total_pictures=None,
        )


def check_paired_fixed_anchor_column_controls(output_dir, native_executable, system_fonts):
    from generate_windows_paired_fixed_anchor_cases import horizontal_contact_variants, horizontal_unequal_variants

    for group, digest, cases in (
        ('paired-fixed-anchor-horizontal-unequal', '1ad0f82c755e205344dc89d790cd7e23f2e6a3acbfbcd4e5de7004d079ef247c', horizontal_unequal_variants()),
        ('paired-fixed-anchor-horizontal-contact-controls', '3ff40ad205274fbef8079b1c9112c652a1f7f0cf44cfeac51444ff9b83edc7c3', horizontal_contact_variants()),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts,
            total_pictures=None,
        )


def check_paired_fixed_anchor_column_contact(output_dir, native_executable, system_fonts):
    from generate_windows_paired_fixed_anchor_cases import horizontal_contact_variants, horizontal_precision_variants

    for group, digest, cases in (
        ('paired-fixed-anchor-horizontal-contact', '0dc00334e0b3d576757049b8c602f2155c495f638fbfc687a7b9f5de783ab300', horizontal_contact_variants((220,))),
        ('paired-fixed-anchor-horizontal-precision', '26c905da5e9b30441c92dc0aee18ba67970ad3e250bda7998a97ebb0774bdf4b', horizontal_precision_variants()),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts,
            total_pictures=None,
        )


def check_paired_fixed_anchor_mixed_runs(output_dir, native_executable, system_fonts):
    from generate_windows_paired_fixed_anchor_cases import horizontal_emu_variants, mixed_anchor_run_variants

    for group, digest, cases in (
        ('paired-fixed-anchor-mixed-runs', 'ace9e88f5311e4d8f96a99e423d5a932bf9c13f4a7bb6e49e9bd8520028f54ac', mixed_anchor_run_variants()),
        ('paired-fixed-anchor-emu-boundaries', '2060720af7ea755c518fbd87f35eb8ded71d4a94d9dd4ddb53c4e804d0ee4f08', horizontal_emu_variants()),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts,
            total_pictures=None,
        )


def check_mixed_picture_run_controls(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_picture_run_cases import mixed_picture_run_controls

    check_continuous_text_break_capture(
        'mixed-picture-run-controls', '01dc68feb2cc70ff2072c24e92f5ac806f26107440a3af9f6c3b90252d59f483',
        mixed_picture_run_controls(), output_dir, native_executable, system_fonts,
        total_pictures=2,
    )


def check_mixed_picture_run_vml(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_picture_run_cases import mixed_picture_run_vml_variants

    check_continuous_text_break_capture(
        'mixed-picture-run-vml', 'a4d2ca0ce06198707f0a56b66ee0c95339f7c3a1d853cf4882c67ff893d2c434',
        mixed_picture_run_vml_variants(), output_dir, native_executable, system_fonts,
        total_pictures=2,
    )


def check_mixed_picture_exact_lines(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_picture_run_cases import inline_choice_variants, inline_height_variants

    for group, digest, cases in (
        ('mixed-picture-inline-choice', '54ae47d601fd16bdea9bbb9921218769f8805f318790bc294fca587ebb455652', inline_choice_variants()),
        ('mixed-picture-inline-exact-heights', '10bf9b65d799e6d45739e8b84de4a7a420d794d03d1b89f8c8ab40a0c6fc443a', inline_height_variants()),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts,
            total_pictures=2,
        )


def check_inline_picture_pairs(output_dir, native_executable, system_fonts):
    from generate_windows_inline_picture_pair_cases import (
        aligned_inline_variants, shifted_inline_variants, two_inline_variants,
    )

    for group, digest, cases in (
        ('inline-pair-exact', '5d8effe3e39656f17f82be21a8f3610599498b4d95387039ccbfc8b65accbcb4',
         two_inline_variants()),
        ('inline-pair-shifted', '2daa5f7b03feee206474cfe9d8eb0c2a946104a57520c5af3f466510296e564f',
         shifted_inline_variants()),
        ('inline-pair-alignment', 'f978b1fb350384ad02c0fc0756a9918bf67f0aeb0eb4c1a5d8bf340f3208f115',
         aligned_inline_variants()),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts,
            total_pictures=2,
        )


def check_exact_line_text_alignment(output_dir, native_executable, system_fonts):
    from generate_windows_inline_picture_pair_cases import (
        exact_text_alignment_variants, inline_alignment_font_variants,
    )

    for group, digest, cases, pictures in (
        ('inline-pair-alignment-fonts', 'a0db04dca681ff12e5305de413ac42f815af1f91ea1786d822b0b3ef3bb32c45',
         inline_alignment_font_variants(), 2),
        ('exact-text-alignment', 'da92114dd54e41a367293c91a69a4ecfcf850c917adeafcfb1aca192d98562fe',
         exact_text_alignment_variants(), 0),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts,
            total_pictures=pictures,
        )


def check_word_content_compatibility(output_dir, native_executable, system_fonts):
    from generate_windows_word_content_compatibility_cases import (
        alternate_variants, monospace_variants, run_alternate_variants,
    )

    for group, digest, cases in (
        ('paragraph-alternates', 'cddaebb702003961a4260c088a5fa0e19c13b64bd61dc41e221474352801fedd',
         alternate_variants()),
        ('run-alternates', '0b3ed758f539f33274547466ba8de1565715314a8796d841be77eae411b26467',
         run_alternate_variants()),
        ('ms-fullwidth-symbols', 'af7e26837e4a1a079b7948c64093ab58f8839d3701dd38770c4130c1cb7cf34f',
         monospace_variants()),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts,
            total_pictures=0,
        )


def check_proportional_line_alignment(output_dir, native_executable, system_fonts):
    from generate_windows_proportional_line_alignment_cases import proportional_variants

    for group, digest, pictures in (
        ('proportional-pictures', '4deb049ff9ebb6b97596b8b0bd3ca20af8e31fffa863609623d8765f0f79ba08', True),
        ('proportional-text', '9109cba1b4952848c1df288edbae39d7b3154ced69d3e2408c1f4c271bd83b62', False),
    ):
        check_continuous_text_break_capture(
            group, digest, proportional_variants(pictures), output_dir, native_executable,
            system_fonts, total_pictures=2 if pictures else 0,
        )


def check_proportional_picture_only(output_dir, native_executable, system_fonts):
    from generate_windows_proportional_line_alignment_cases import (
        proportional_picture_mark_variants, proportional_picture_only_variants,
    )

    for group, digest, cases in (
        ('proportional-picture-only', '66c25c70b2c32121258838ea0e8f95de34501e639f7583690a25bfa8bebcee09',
         proportional_picture_only_variants()),
        ('proportional-picture-marks', 'e01470282807ce88a2534c55ec0f0ca6ec3c4f32d97b6192b8f9f4bc00797551',
         proportional_picture_mark_variants()),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts, total_pictures=2,
        )



def check_proportional_page_fit(output_dir, native_executable, system_fonts):
    from generate_windows_proportional_line_alignment_cases import proportional_page_fit_variants

    check_continuous_text_break_capture(
        'proportional-page-fit', '1ed7a046eafe4368ca9284cae9b4efbecef62a896e7ba565936964fd394077af',
        proportional_page_fit_variants(), output_dir, native_executable, system_fonts,
        total_pictures=2,
    )


def check_kept_proportional_lines(output_dir, native_executable, system_fonts):
    from generate_windows_kept_proportional_picture_cases import (
        is_keep_lines_regression, kept_picture_line_variants,
    )

    check_continuous_text_break_capture(
        'proportional-picture-keep-controls', 'a7aba80535b63ed17373ec86b8b83b2a33a32040f7233969886d25a913fd0419',
        (case for case in kept_picture_line_variants() if not is_keep_lines_regression(case)),
        output_dir, native_executable, system_fonts, total_pictures=2,
    )
    check_continuous_text_break_capture(
        'proportional-picture-keep-lines', '15a3b029a5576828f343289487a82640b9977ed0f87635430fa4322aecc7b3fa',
        (case for case in kept_picture_line_variants() if is_keep_lines_regression(case)),
        output_dir, native_executable, system_fonts, total_pictures=2,
    )


PICTURE_TAB_REGRESSION_GROUPS = frozenset(
    'proportional-picture-border-mix-' + label
    for label in (
        'tab-keep', 'tab-stop', 'left-tab-edge', 'aligned-tabs', 'indented-tabs',
        'roomy-tab', 'decimal-picture', 'integer-picture', 'tab-words',
        'signed-picture', 'spaced-tab-text',
        'positional-picture', 'positional-indent',
        'ptab-column-spaces', 'ptab-column-unkept',
        'ptab-line',
        'ptab-line-edge',
        'ptab-line-edge-indent',
        'ptab-line-edge-unkept', 'ptab-line-edge-unequal',
        'ptab-line-edge-keep-lines', 'ptab-line-edge-keep-lines-unkept',
        'ptab-line-edge-keep-lines-no-widow',
        'ptab-line-edge-keep-lines-no-widow-kept',
        'ptab-kept-flow-equal',
        'ptab-kept-flow-right-margin-uneven',
        'ptab-kept-tab-after-br',
        'ptab-kept-tab-after-col',
        'ptab-kept-tab-after-br-medium-math-ideo',
        'ptab-kept-tab-after-br-punctuation-ideo',
        'ptab-kept-tab-after-br-sixth-ideo',
        'ptab-kept-tab-after-page-medium-math-ideo',
        'ptab-kept-tab-after-page-punctuation-ideo',
        'ptab-kept-tab-after-page-sixth-ideo',
        'ptab-kept-tab-after-br-ideo-medium-math',
        'ptab-kept-tab-after-br-ideo-punctuation',
        'ptab-kept-tab-after-br-ideo-sixth',
        'ptab-kept-tab-after-col-medium-math-ideo',
        'ptab-kept-tab-after-col-medium-math-only',
        'ptab-kept-tab-after-col-punctuation-ideo',
        'ptab-kept-tab-after-col-punctuation-only',
        'ptab-kept-tab-after-col-sixth-ideo',
        'ptab-kept-tab-after-col-sixth-only',
        'ptab-kept-tab-after-col-third-double',
        'ptab-kept-tab-after-col-ideo-medium-math',
        'ptab-kept-tab-after-col-ideo-punctuation',
        'ptab-kept-tab-after-col-ideo-sixth',
        'ptab-kept-tab-after-page-ideo-medium-math',
        'ptab-kept-tab-after-page-ideo-punctuation',
        'ptab-kept-tab-after-page-ideo-sixth',
        'ptab-kept-tab-after-br-medium-math-only',
        'ptab-kept-tab-after-br-punctuation-only',
        'ptab-kept-tab-after-br-sixth-only',
        'ptab-kept-tab-after-page-medium-math-only',
        'ptab-kept-tab-after-page-punctuation-only',
        'ptab-kept-tab-after-page-sixth-only',
        'ptab-kept-tab-after-page-third-double',
        'ptab-kept-tab-after-br-emquad',
        'ptab-kept-tab-after-br-enquad',
        'ptab-kept-tab-after-br-ideo-quarter',
        'ptab-kept-tab-after-page-ideo-quarter',
        'ptab-kept-tab-after-br-ideo-hair',
        'ptab-kept-tab-after-br-ideo-third',
        'ptab-kept-tab-after-br-quarter-ideo',
        'ptab-kept-tab-after-br-quarter-only',
        'ptab-kept-tab-after-br-third-double',
        'ptab-kept-tab-after-col-ideo-quarter',
        'ptab-kept-tab-after-page-ideo-hair',
        'ptab-kept-tab-after-page-ideo-third',
        'ptab-kept-tab-after-page-quarter-ideo',
        'ptab-kept-tab-after-page-quarter-only',
        'ptab-kept-tab-after-br-ideo-emquad',
        'ptab-kept-tab-after-br-ideo-enquad',
        'ptab-kept-tab-after-page-ideo-emquad',
        'ptab-kept-tab-after-page-ideo-enquad',
        'ptab-kept-tab-ideo-medium-math-para-end',
        'ptab-kept-tab-ideo-punctuation-para-end',
        'ptab-kept-tab-ideo-sixth-para-end',
        'ptab-kept-tab-medium-math-ideo-para-end',
        'ptab-kept-tab-medium-math-para-end',
        'ptab-kept-tab-punctuation-ideo-para-end',
        'ptab-kept-tab-punctuation-para-end',
        'ptab-kept-tab-sixth-ideo-para-end',
        'ptab-kept-tab-sixth-para-end',
        'ptab-kept-tab-third-double-para-end',
        'ptab-kept-tab-ideo-double-para-end',
        'ptab-kept-tab-ideo-narrow-para-end',
        'ptab-kept-tab-ideo-only-para-end',
        'ptab-kept-tab-ideo-quarter-para-end',
        'ptab-kept-tab-narrow-ideo-para-end',
        'ptab-kept-tab-quarter-ideo-para-end',
        'ptab-kept-tab-fig-ideo-para-end',
        'ptab-kept-tab-hair-ideo-para-end',
        'ptab-kept-tab-ideo-fig-para-end',
        'ptab-kept-tab-ideo-hair-para-end',
        'ptab-kept-tab-ideo-nbsp-para-end',
        'ptab-kept-tab-nbsp-ideo-para-end',
        'ptab-kept-tab-ideo-medium-math-para-end-split',
        'ptab-kept-tab-punctuation-ideo-para-end-split',
        'ptab-kept-tab-ideo-sixth-para-end-split',
        'ptab-kept-tab-third-double-para-end-split',
        'ptab-kept-tab-ideo-medium-math-para-end-styled',
        'ptab-kept-tab-punctuation-ideo-para-end-styled',
        'ptab-kept-tab-ideo-fig-para-end-styled',
        'ptab-kept-tab-hair-ideo-para-end-styled',
        'ptab-kept-tab-ideo-medium-math-para-end-bookmark',
        'ptab-kept-tab-punctuation-ideo-para-end-bookmark',
        'ptab-kept-tab-ideo-sixth-para-end-bookmark',
        'ptab-kept-tab-third-double-para-end-bookmark',
        'ptab-kept-tab-ideo-medium-math-para-end-small',
        'ptab-kept-tab-punctuation-ideo-para-end-small',
        'ptab-kept-tab-ideo-medium-math-para-end-large',
        'ptab-kept-tab-punctuation-ideo-para-end-large',
        'ptab-kept-tab-after-br-ideo-sixth-split',
        'ptab-kept-tab-after-br-sixth-ideo-split',
        'ptab-kept-tab-after-col-ideo-sixth-split',
        'ptab-kept-tab-after-col-sixth-ideo-split',
        'ptab-kept-tab-after-page-ideo-sixth-split',
        'ptab-kept-tab-after-page-sixth-ideo-split',
        'ptab-kept-tab-after-br-ideo-sixth-bookmark',
        'ptab-kept-tab-after-br-sixth-ideo-bookmark',
        'ptab-kept-tab-after-col-ideo-sixth-bookmark',
        'ptab-kept-tab-after-col-sixth-ideo-bookmark',
        'ptab-kept-tab-after-page-ideo-sixth-bookmark',
        'ptab-kept-tab-after-page-sixth-ideo-bookmark',
        'ptab-kept-tab-after-br-ideo-sixth-small',
        'ptab-kept-tab-after-br-sixth-ideo-small',
        'ptab-kept-tab-after-col-ideo-sixth-small',
        'ptab-kept-tab-after-col-sixth-ideo-small',
        'ptab-kept-tab-after-page-ideo-sixth-small',
        'ptab-kept-tab-after-page-sixth-ideo-small',
        'ptab-kept-tab-after-br-ideo-sixth-large',
        'ptab-kept-tab-after-br-sixth-ideo-large',
        'ptab-kept-tab-after-col-ideo-sixth-large',
        'ptab-kept-tab-after-col-sixth-ideo-large',
        'ptab-kept-tab-after-page-ideo-sixth-large',
        'ptab-kept-tab-after-page-sixth-ideo-large',
        'ptab-kept-tab-after-br-ideo-sixth-hyperlink',
        'ptab-kept-tab-after-br-sixth-ideo-hyperlink',
        'ptab-kept-tab-after-col-ideo-sixth-hyperlink',
        'ptab-kept-tab-after-col-sixth-ideo-hyperlink',
        'ptab-kept-tab-after-page-ideo-sixth-hyperlink',
        'ptab-kept-tab-after-page-sixth-ideo-hyperlink',
        'ptab-kept-tab-after-br-ideo-sixth-content-control',
        'ptab-kept-tab-after-br-sixth-ideo-content-control',
        'ptab-kept-tab-after-col-ideo-sixth-content-control',
        'ptab-kept-tab-after-col-sixth-ideo-content-control',
        'ptab-kept-tab-after-page-ideo-sixth-content-control',
        'ptab-kept-tab-after-page-sixth-ideo-content-control',
        'ptab-kept-tab-after-br-ideo-sixth-link-break',
        'ptab-kept-tab-after-br-sixth-ideo-link-break',
        'ptab-kept-tab-after-col-ideo-sixth-link-break',
        'ptab-kept-tab-after-col-sixth-ideo-link-break',
        'ptab-kept-tab-after-page-ideo-sixth-link-break',
        'ptab-kept-tab-after-page-sixth-ideo-link-break',
        'ptab-kept-tab-after-br-ideo-sixth-sdt-break',
        'ptab-kept-tab-after-br-sixth-ideo-sdt-break',
        'ptab-kept-tab-after-col-ideo-sixth-sdt-break',
        'ptab-kept-tab-after-col-sixth-ideo-sdt-break',
        'ptab-kept-tab-after-page-ideo-sixth-sdt-break',
        'ptab-kept-tab-after-page-sixth-ideo-sdt-break',
        'ptab-kept-tab-after-br-ideo-sixth-link-sdt',
        'ptab-kept-tab-after-br-sixth-ideo-link-sdt',
        'ptab-kept-tab-after-col-ideo-sixth-link-sdt',
        'ptab-kept-tab-after-col-sixth-ideo-link-sdt',
        'ptab-kept-tab-after-page-ideo-sixth-link-sdt',
        'ptab-kept-tab-after-page-sixth-ideo-link-sdt',
        'ptab-kept-tab-after-br-ideo-sixth-sdt-link',
        'ptab-kept-tab-after-br-sixth-ideo-sdt-link',
        'ptab-kept-tab-after-col-ideo-sixth-sdt-link',
        'ptab-kept-tab-after-col-sixth-ideo-sdt-link',
        'ptab-kept-tab-after-page-ideo-sixth-sdt-link',
        'ptab-kept-tab-after-page-sixth-ideo-sdt-link',
        'ptab-kept-tab-after-br-ideo-sixth-ins-break',
        'ptab-kept-tab-after-br-sixth-ideo-ins-break',
        'ptab-kept-tab-after-col-ideo-sixth-ins-break',
        'ptab-kept-tab-after-col-sixth-ideo-ins-break',
        'ptab-kept-tab-after-page-ideo-sixth-ins-break',
        'ptab-kept-tab-after-page-sixth-ideo-ins-break',
        'ptab-kept-tab-after-br-ideo-sixth-del-space',
        'ptab-kept-tab-after-br-sixth-ideo-del-space',
        'ptab-kept-tab-after-col-ideo-sixth-del-space',
        'ptab-kept-tab-after-col-sixth-ideo-del-space',
        'ptab-kept-tab-after-page-ideo-sixth-del-space',
        'ptab-kept-tab-after-page-sixth-ideo-del-space',
        'ptab-kept-tab-after-br-ideo-sixth-orig-ins-space',
        'ptab-kept-tab-after-br-sixth-ideo-orig-ins-space',
        'ptab-kept-tab-after-col-ideo-sixth-orig-ins-space',
        'ptab-kept-tab-after-col-sixth-ideo-orig-ins-space',
        'ptab-kept-tab-after-page-ideo-sixth-orig-ins-space',
        'ptab-kept-tab-after-page-sixth-ideo-orig-ins-space',
        'ptab-kept-tab-after-br-ideo-sixth-orig-del-break',
        'ptab-kept-tab-after-br-sixth-ideo-orig-del-break',
        'ptab-kept-tab-after-col-ideo-sixth-orig-del-break',
        'ptab-kept-tab-after-col-sixth-ideo-orig-del-break',
        'ptab-kept-tab-after-page-ideo-sixth-orig-del-break',
        'ptab-kept-tab-after-page-sixth-ideo-orig-del-break',
        'ptab-kept-tab-after-br-ideo-sixth-move-from-break',
        'ptab-kept-tab-after-br-sixth-ideo-move-from-break',
        'ptab-kept-tab-after-col-ideo-sixth-move-from-break',
        'ptab-kept-tab-after-col-sixth-ideo-move-from-break',
        'ptab-kept-tab-after-page-ideo-sixth-move-from-break',
        'ptab-kept-tab-after-page-sixth-ideo-move-from-break',
        'ptab-kept-tab-after-br-ideo-sixth-move-to-break',
        'ptab-kept-tab-after-br-sixth-ideo-move-to-break',
        'ptab-kept-tab-after-col-ideo-sixth-move-to-break',
        'ptab-kept-tab-after-col-sixth-ideo-move-to-break',
        'ptab-kept-tab-after-page-ideo-sixth-move-to-break',
        'ptab-kept-tab-after-page-sixth-ideo-move-to-break',
        'ptab-kept-tab-after-br-ideo-sixth-view-del',
        'ptab-kept-tab-after-br-sixth-ideo-view-del',
        'ptab-kept-tab-after-col-ideo-sixth-view-del',
        'ptab-kept-tab-after-col-sixth-ideo-view-del',
        'ptab-kept-tab-after-page-ideo-sixth-view-del',
        'ptab-kept-tab-after-page-sixth-ideo-view-del',
        'ptab-kept-tab-after-br-ideo-sixth-view-move',
        'ptab-kept-tab-after-br-sixth-ideo-view-move',
        'ptab-kept-tab-after-col-ideo-sixth-view-move',
        'ptab-kept-tab-after-col-sixth-ideo-view-move',
        'ptab-kept-tab-after-page-ideo-sixth-view-move',
        'ptab-kept-tab-after-page-sixth-ideo-view-move',
        'ptab-kept-tab-after-br-ideo-sixth-link-ins',
        'ptab-kept-tab-after-br-sixth-ideo-link-ins',
        'ptab-kept-tab-after-col-ideo-sixth-link-ins',
        'ptab-kept-tab-after-col-sixth-ideo-link-ins',
        'ptab-kept-tab-after-br-ideo-sixth-sdt-del',
        'ptab-kept-tab-after-br-sixth-ideo-sdt-del',
        'ptab-kept-tab-after-col-ideo-sixth-sdt-del',
        'ptab-kept-tab-after-col-sixth-ideo-sdt-del',
        'ptab-kept-tab-after-br-ideo-sixth-rev-old',
        'ptab-kept-tab-after-br-sixth-ideo-rev-old',
        'ptab-kept-tab-after-col-ideo-sixth-rev-old',
        'ptab-kept-tab-after-col-sixth-ideo-rev-old',
        'ptab-kept-tab-after-page-ideo-sixth-rev-old',
        'ptab-kept-tab-after-page-sixth-ideo-rev-old',
        'ptab-kept-tab-after-br-ideo-sixth-rev-new',
        'ptab-kept-tab-after-br-sixth-ideo-rev-new',
        'ptab-kept-tab-after-col-ideo-sixth-rev-new',
        'ptab-kept-tab-after-col-sixth-ideo-rev-new',
        'ptab-kept-tab-after-page-ideo-sixth-rev-new',
        'ptab-kept-tab-after-page-sixth-ideo-rev-new',
        'ptab-kept-tab-quarter-para-end',
        'ptab-kept-tab-after-br-hair-ideo',
        'ptab-kept-tab-after-page-hair-ideo',
        'ptab-kept-tab-after-br-third-ideo',
        'ptab-kept-tab-after-page-third-ideo',
        'ptab-kept-tab-after-br-en-only',
        'ptab-kept-tab-after-br-em-only',
        'ptab-kept-tab-after-page-en-only',
        'ptab-kept-tab-after-page-em-only',
        'ptab-kept-tab-after-col-enquad',
        'ptab-kept-tab-after-col-emquad',
        'ptab-kept-tab-after-br-third-only',
        'ptab-kept-tab-after-page-enquad',
        'ptab-kept-tab-after-page-emquad',
        'ptab-kept-tab-after-br-ideo-nbsp-narrow',
        'ptab-kept-tab-after-page-ideo-nbsp-narrow',
        'ptab-kept-tab-after-col-ideo-nbsp-narrow',
        'ptab-kept-tab-after-page-fig-ideo',
        'ptab-kept-tab-after-col-ideo-fig',
        'ptab-kept-tab-after-br-narrow-nbsp-ideo',
        'ptab-kept-tab-after-page-narrow-nbsp-ideo',
        'ptab-kept-tab-after-col-narrow-nbsp-ideo',
        'ptab-kept-tab-after-br-narrow-ideo-em',
        'ptab-kept-tab-after-page-narrow-ideo-em',
        'ptab-kept-tab-after-br-em-narrow-ideo',
        'ptab-kept-tab-after-page-em-narrow-ideo',
        'ptab-kept-tab-after-br-fig-ideo-pair',
        'ptab-kept-tab-after-page-fig-ideo-pair',
        'ptab-kept-tab-after-col-fig-ideo-pair',
        'ptab-kept-tab-after-br-ideo-fig-pair',
        'ptab-kept-tab-after-page-ideo-fig-pair',
        'ptab-kept-tab-after-col-ideo-fig-pair',
        'ptab-kept-tab-after-br-fig-ideo-em',
        'ptab-kept-tab-after-page-fig-ideo-em',
        'ptab-kept-tab-after-br-em-fig-ideo',
        'ptab-kept-tab-after-page-em-fig-ideo',
        'ptab-kept-tab-after-page-fig-only',
        'ptab-kept-tab-after-col-fig-only',
        'ptab-kept-tab-after-page-fig-em',
        'ptab-kept-tab-after-col-fig-em',
        'ptab-kept-tab-after-page-narrow-fig-pair',
        'ptab-kept-tab-after-col-narrow-fig-pair',
        'ptab-kept-tab-after-page-fig-narrow-pair',
        'ptab-kept-tab-after-col-fig-narrow-pair',
        'ptab-kept-tab-after-br-narrow-ideo-pair',
        'ptab-kept-tab-after-page-narrow-ideo-pair',
        'ptab-kept-tab-after-col-narrow-ideo-pair',
        'ptab-kept-tab-after-page-ideo-fig',
        'ptab-kept-tab-after-col-fig-ideo',
        'ptab-kept-tab-after-page-ideo-narrow-pair',
        'ptab-kept-tab-after-col-ideo-narrow-pair',
        'ptab-kept-tab-after-page-narrow-ideo',
        'ptab-kept-tab-after-col-ideo-narrow',
        'ptab-kept-tab-after-page-ideo-narrow',
        'ptab-kept-tab-after-col-narrow-ideo',
        'ptab-kept-tab-after-page-narrow-only',
        'ptab-kept-tab-after-col-narrow-only',
        'ptab-kept-tab-after-br-narrow-ideo',
        'ptab-kept-tab-after-br-ideo-narrow',
        'ptab-kept-tab-after-br-ideo-narrow-pair',
        'ptab-kept-tab-after-br-ideo-nbsp',
        'ptab-kept-tab-after-page-ideo-nbsp',
        'ptab-kept-tab-after-col-nbsp-ideo',
        'ptab-kept-tab-after-br-narrow-only',
        'ptab-kept-tab-after-br-fig-only',
        'ptab-kept-tab-after-br-nbsp-ideo',
        'ptab-kept-tab-after-br-wide-blanks',
        'ptab-kept-tab-after-br-ideo-only',
        'ptab-kept-tab-after-br-wide-fig',
        'ptab-kept-tab-after-br-fig-wide',
        'ptab-kept-tab-after-br-nbsp-thin',
        'ptab-kept-tab-after-page-nbsp',
        'ptab-kept-tab-after-col-wide-blanks',
        'ptab-kept-tab-after-br-nbsp-empty',
        'ptab-kept-tab-after-br-mixed',
        'ptab-kept-tab-after-col-nbsp',
        'ptab-kept-tab-after-page-fig',
        'ptab-kept-tab-after-br-nbsp',
        'ptab-kept-tab-after-col-fig',
        'ptab-kept-tab-after-page-wide',
        'ptab-kept-tab-after-br-ascii',
        'ptab-kept-tab-after-br-space',
        'ptab-kept-tab-after-br-empty',
        'ptab-kept-tab-after-page-empty',
        'ptab-kept-tab-after-col-empty',
        'ptab-kept-tab-after-br-no-tab',
        'ptab-kept-tab-after-page-no-tab',
        'ptab-kept-tab-after-col-no-tab',
        'ptab-kept-tab-after-br-wide-text',
        'ptab-kept-tab-after-page-default',
        'ptab-kept-tab-after-page-center',
        'ptab-kept-tab-after-br-default',
        'ptab-kept-tab-after-br-behind',
        'ptab-kept-tab-after-col-default',
        'ptab-kept-tab-after-col-behind',
        'ptab-kept-tab-after-br-left-near',
        'ptab-kept-tab-after-br-left-center',
        'ptab-kept-tab-after-br-right',
        'ptab-kept-tab-after-br-decimal',
        'ptab-kept-tab-after-col-left-near',
        'ptab-kept-tab-after-col-left-center',
        'ptab-kept-tab-after-col-right',
        'ptab-kept-tab-after-col-decimal',
        'ptab-kept-tab-after-br-center',
        'ptab-kept-tab-after-br-center-left',
        'ptab-kept-tab-after-col-center',
        'ptab-kept-tab-after-col-center-left',
        'ptab-kept-tab-two-left',
        'ptab-kept-tab-two-center',
        'ptab-kept-tab-center-before',
        'ptab-kept-tab-right-edge',
        'ptab-kept-tab-dec-out',
        'ptab-kept-tab-cont-text',
        'ptab-kept-tab-edge-heights',
        'ptab-kept-tab-pos-edge',
        'ptab-kept-tab-pos-far',
        'ptab-kept-tab-pos-in',
        'ptab-kept-tab-pos-out',
        'ptab-kept-tab-pos-near',
        'ptab-kept-tab-nbsp',
        'ptab-kept-tab-shy-blanks',
        'ptab-kept-tab-fig-blanks',
        'ptab-kept-tab-med-blanks',
        'ptab-kept-hair-end',
        'ptab-kept-narrow-nbsp',
        'ptab-kept-next-words',
        'ptab-kept-tab-wide-end',
        'ptab-kept-room-right-end-space',
        'ptab-kept-room-right-end-nbsp',
        'ptab-kept-room-right-tab-left-out',
        'ptab-kept-room-right-tab-right-out',
        'ptab-kept-room-right-signed',
        'ptab-kept-flow-right-hang-wide-mid',
        'ptab-kept-room-right-hang-margin',
        'ptab-kept-room-right-hang-indent',
        'ptab-kept-flow-right-hang-tight-mid',
        'ptab-kept-flow-right-hang-tight-first',
        'ptab-loose-line-right-hang',
        'ptab-loose-flow-right-hang',
        'ptab-kept-flow-center-hang',
        'ptab-kept-flow-left-hang',
        'ptab-kept-line-right-hang-margin',
        'ptab-kept-line-right-hang-indent',
        'ptab-kept-flow-right-margin-mixed-lines',
        'ptab-kept-flow-right-indent-mixed-lines',
        'ptab-kept-flow-right-margin-cross-indent',
        'ptab-kept-flow-right-indent-cross-indent',
        'ptab-kept-flow-right-margin-hang-depth',
        'ptab-kept-flow-right-margin-first-line',
        'ptab-kept-flow-right-indent-first-line',
        'ptab-kept-flow-right-margin-signed',
        'ptab-kept-flow-right-indent-signed',
        'ptab-kept-flow-right-thin-figure',
        'ptab-kept-flow-right-margin-ascii',
        'ptab-kept-flow-right-margin-indented',
        'ptab-kept-flow-left-uneven-indent',
        'ptab-kept-flow-right-single-indent',
        'ptab-kept-flow-center-uneven-indent',
        'ptab-kept-flow-right-uneven-indent',
        'ptab-kept-line-right-indent',
        'ptab-kept-flow-right-indent-blanks',
        'ptab-kept-flow-right-indent',
        'ptab-kept-flow-right-ascii-mix',
        'ptab-kept-flow-left-space-mix',
        'ptab-kept-flow-center-ascii-mix',
        'ptab-kept-flow-center-indent',
        'ptab-kept-flow-room-mixed',
        'ptab-kept-flow-wide-mixed',
        'ptab-kept-flow-right-spaces',
        'ptab-kept-flow-space-controls',
        'ptab-kept-flow-wide-last-typographic-spaces',
        'ptab-kept-flow-wide-last-unicode-spaces',
        'ptab-kept-flow-wide-last-indent',
        'ptab-kept-flow-wide-last-room-blank-length',
        'ptab-kept-flow-wide-last-blank-length',
        'ptab-kept-flow-wide-last-room',
        'ptab-kept-flow-wide-last',
        'ptab-kept-flow-reversed',
        'ptab-kept-flow-linked',
        'ptab-left-flow-keep-widow',
        'ptab-kept-flow-breaks',
        'ptab-left-breaks',
        'ptab-page-trailing',
        'ptab-column-trailing',
        'ptab-line-edge-narrow-keep-lines',
        'ptab-line-edge-keep-lines-spaces',
        'ptab-roomy-line-spaces',
        'ptab-line-edge-crossed',
        'ptab-line-edge-unequal-indent',
        'ptab-line-unkept', 'ptab-line-single',
        'ptab-roomy-line',
        'ptab-page',
        'ptab-page-unkept', 'ptab-page-single',
    )
)


def check_bordered_proportional_pictures(
    output_dir, native_executable, system_fonts, *, picture_tab_mode='include',
):
    require(picture_tab_mode in ('include', 'only', 'skip'), 'Unknown picture tab mode')
    from generate_windows_bordered_proportional_picture_cases import (
        aligned_picture_border_variants, authored_picture_column_flow_variants,
        authored_picture_column_variants, bordered_picture_variants,
        column_picture_border_variants, consecutive_picture_column_break_variants,
        is_border_fit_regression,
        keep_next_picture_border_variants, kept_picture_border_variants, picture_border_padding_variants,
        last_wide_picture_column_variants, picture_column_break_across_page_variants,
        consecutive_leading_picture_column_border_variants,
        consecutive_inline_picture_column_border_variants,
        consecutive_wide_picture_column_border_variants,
        consecutive_equal_picture_column_border_variants,
        alternating_picture_break_variants, mixed_picture_break_variants, small_picture_border_variants,
        separated_picture_break_variants,
        fixed_picture_positional_tab_variants,
        picture_position_tab_break_variants, picture_position_tab_line_space_variants,
        picture_position_tab_flow_control_variants,
        picture_position_tab_ending_variants,
        fixed_picture_spaced_tab_variants,
        fixed_picture_signed_tab_variants,
        fixed_picture_long_aligned_tab_variants,
        fixed_picture_numeric_tab_variants,
        fixed_picture_roomy_aligned_tab_variants,
        fixed_picture_indented_tab_variants,
        fixed_picture_aligned_tab_variants,
        fixed_picture_left_tab_edge_variants,
        fixed_picture_tab_before_break_variants,
        fixed_picture_before_successor_variants,
        fixed_picture_tall_successor_variants,
        fixed_picture_combined_keep_variants,
        fixed_bordered_text_column_break_variants,
        keep_next_fixed_picture_break_position_variants,
        keep_next_fixed_picture_break_variants,
        repeated_fixed_picture_column_break_variants,
        no_widow_fixed_picture_break_variants,
        after_leading_fixed_picture_break_variants,
        fixed_picture_wide_first_column_break_variants,
        fixed_picture_kept_layout_variants,
        unequal_fixed_picture_column_break_variants,
        unequal_fixed_picture_boundary_variants,
        unequal_minimum_picture_break_variants,
        unequal_exact_picture_break_variants,
        unequal_short_fixed_picture_break_variants,
        fixed_picture_break_boundary_variants,
        minimum_mixed_picture_break_variants,
        exact_mixed_picture_break_variants,
        small_exact_mixed_picture_break_variants,
        opening_text_alignment_boundary_variants,
        mixed_picture_alignment_boundary_variants,
        small_mixed_picture_alignment_variants,
        separated_mixed_picture_alignment_variants,
        mixed_picture_alignment_variants,
        picture_opening_padding_variants,
        kept_alternating_picture_padding_variants,
        separated_alternating_picture_padding_variants,
        alternating_picture_padding_variants,
        mixed_picture_padding_transition_variants,
        mixed_picture_maximum_padding_variants,
        mixed_picture_padding_boundary_variants,
        kept_mixed_picture_padding_variants,
        mixed_picture_padding_variants,
        separated_alternating_picture_boundary_variants,
        kept_separated_alternating_picture_variants,
        separated_alternating_picture_variants,
        separated_picture_keep_width_variants,
        picture_separated_keep_boundary_variants,
        picture_separated_kept_variants,
        picture_separated_widow_off_variants,
        mixed_picture_widow_off_variants,
        mixed_picture_keep_text_prefix_variants,
        mixed_picture_leading_join_variants,
        mixed_picture_keep_boundary_variants,
        equal_column_mixed_picture_pagination_variants,
        mixed_picture_keep_variants,
        equal_column_alternating_picture_break_variants,
        equal_column_mixed_picture_break_variants,
        three_unequal_picture_column_boundary_variants, three_unequal_picture_column_variants,
        unequal_picture_column_boundary_variants,
        unequal_picture_column_split_variants, unequal_picture_column_variants,
    )

    captures = (
        ('proportional-picture-border-controls', '001b5407b7958f8e635c072d03d7c128fe7ea463fb39f6ec3a5ee090458a8de2',
         (case for case in bordered_picture_variants() if not is_border_fit_regression(case))),
        ('proportional-picture-border-fit', '83b6df0780dd87e7879add13743293714d553fa5b16077f5c5ad5ac382149a70',
         (case for case in bordered_picture_variants() if is_border_fit_regression(case))),
        ('proportional-picture-border-aligned', 'eb55cbcd357ac4bc486b4ae7b7b3e19282a90377ec7f0b27e2f4ead974c41e1e', aligned_picture_border_variants()),
        ('proportional-picture-border-padding', 'fd517f8f5470f956340fcc33f67e9df05b142c8d9fb77b4c5408f9ebe2b12763',
         (case for space in (0, 4) for case in picture_border_padding_variants(space))),
        ('proportional-picture-border-keep-lines', '43b67bca76448acbfd859d4950bd79c416e615f87bc61b4ccc13c70a93b6f12d', kept_picture_border_variants()),
        ('proportional-picture-border-keep-next', 'a052997cea345151bf1e7b998b8273400ee4d7e0cc6efeb713aff0837a975949', keep_next_picture_border_variants()),
        ('proportional-picture-border-small', 'db8bdb6f4f81dac18029785e0069ed06bb031125166ac6d2d492cddd6a65b27c', small_picture_border_variants()),
        ('proportional-picture-border-wide-columns', 'a77284b3fc09f09b07bfece1b9e00d63e741cf8718892505a2a9b1daa6950559', column_picture_border_variants('wide-columns')),
        ('proportional-picture-border-split-columns', 'bc274f56458b05b371d5e2f55004f53ddc94ec20ae56264797e28c6749dc64e3', column_picture_border_variants('split-columns')),
        ('proportional-picture-border-columns', '4155e04223db70223b29aefb19df93000fc78f2af4be09c700c1964e5bb371d3', column_picture_border_variants('two-columns')),
        ('proportional-picture-border-column-boundaries', '0210473e7590e0a71b1eedc2cb8cd9f747eabff418d7005644befc1fb1ee3450',
         column_picture_border_variants('two-columns', (162, 166, 170, 176, 182, 188))),
        ('proportional-picture-border-three-columns', 'edfc30d929b2eac5611f5e9df85d2867cfc239112d1e239fe2f8652cdb09930b',
         column_picture_border_variants('three-columns', (163, 173, 190))),
        ('proportional-picture-border-unequal-controls', 'eeefece951621447049297581f2bebb4f536ed0a164d1639e3b927f7e5ea5145',
         (case for case, _ in unequal_picture_column_variants(controls=True))),
        ('proportional-picture-border-unequal-fit', '86604e52ea0b6596f24f8210629d4356543da31a7eebf7158c9a28094fa3fd04',
         (case for case, _ in unequal_picture_column_variants(controls=False))),
        ('proportional-picture-border-unequal-boundaries', '0825eb27e270cdf5d28ba543009c489a6567fa4dd71164e386c3e1f705183a13',
         (case for case, _ in unequal_picture_column_boundary_variants())),
        ('proportional-picture-border-unequal-split', '154e7f8b5b851926520dc12d59eabe8c5a83741a7bcc0bf771a55fd5cf159c4e',
         (case for case, _ in unequal_picture_column_split_variants())),
        ('proportional-picture-border-unequal-three-controls', '360690d591efb2076052e7146ad80b2a2fcfa53889bc3de309098de584a435d7',
         (case for case, _ in three_unequal_picture_column_variants(controls=True))),
        ('proportional-picture-border-unequal-three-fit', '4267637ae92a45d8ca8711ff2759cc8a1d76e5074f0e246320bbdec236b1dd66',
         (case for case, _ in three_unequal_picture_column_variants(controls=False))),
        ('proportional-picture-border-three-last-wide', '120bb5a774bd55fec42fdd32aa33ec3b4ec2d585f73328035f7cb6409f5e852f',
         (case for case, _ in last_wide_picture_column_variants())),
        ('proportional-picture-border-unequal-three-boundaries', 'd1a785965e00a2458320d002c2b7bbe749f3d7386c4cea223507857d650237bb',
         (case for case, _ in three_unequal_picture_column_boundary_variants())),
        ('proportional-picture-border-authored-controls', '656d8636b1a8206ddc8f49ae690256afc5f00846a29eb703cee8bbf81f68d29d',
         (case for case, _, _ in authored_picture_column_variants(controls=True))),
        ('proportional-picture-border-authored-fit', '96414004b56473a45206298811bb7c3c9062af4f282d6a23d87df66ab4fe807b',
         (case for case, _, _ in authored_picture_column_variants(controls=False))),
        ('proportional-picture-border-authored-flow', 'aa3404ce229434cb848bdff8b2ada5d07646e360502c9159901f96b009f1aac6',
         (case for case, _, _ in authored_picture_column_flow_variants())),
        ('proportional-picture-border-double-break', 'a9254146e3b32c22b4988b0244632d65b21b6aa407e8fd21d5019570db6b7f5c',
         (case for case, _ in consecutive_picture_column_break_variants())),
        ('proportional-picture-border-next-page', '585cfc5d49864c6ad6730fca0475f4bf2d2c16292e26a9d2547868f436b5132e',
         (case for case, _, _ in picture_column_break_across_page_variants())),
        ('proportional-picture-border-chain-wide', '5d079edea19d5868b49be33011213c1a3b7025e7cd9b812ca8c7272698a17ff0',
         (case for case, _, _ in consecutive_wide_picture_column_border_variants())),
        ('proportional-picture-border-chain-equal', '891ce3ff6edeccc6808dbf8c96f906cd3e8445482ef61fc432d0b27f6eff12f6',
         (case for case, _, _ in consecutive_equal_picture_column_border_variants(2))),
        ('proportional-picture-border-chain-equal-three', '40606ce65bf69443ba284def46ea6f15bc34866996aac8dc6bb8cea900eafd51',
         (case for case, _, _ in consecutive_equal_picture_column_border_variants(3))),
        ('proportional-picture-border-mix-continuation', 'fdb67b0932ce6984fe88813414106c952f57f72e5891a5e45b7a335961cb4cd6',
         (case for case, *_ in mixed_picture_break_variants(controls=False))),
        ('proportional-picture-border-mix-controls', '20a9f1e2f9e3f9fc3d4ae0ec2b8baf3704694fd02769839823be88b74e5cba5e',
         (case for case, *_ in mixed_picture_break_variants(controls=True))),
        ('proportional-picture-border-mix-triple', 'bb176d965b68b3a47fe5de8248a0dc85c4476b5475d50fb6f8a7d8e57dc131f1',
         (case for case, _, _ in alternating_picture_break_variants())),
        ('proportional-picture-border-mix-separated', '46adc98e6a549a0c0b0b2de595979cb93815e917e6443c80d7b9e1ca0b6dcee3',
         (case for case, *_ in separated_picture_break_variants())),
        ('proportional-picture-border-mix-positional-indent', '013c3d5aa218e733ade55931760213c33323b84ba27802c9a3cfec0bf9843799',
         (case for case, *_ in fixed_picture_positional_tab_variants('indent'))),
        ('proportional-picture-border-mix-positional-picture', 'd500d3e15cd8c3bc971570483c9a6bb13433bcdcd1d2512dcf350cf6eb79ca16',
         (case for case, *_ in fixed_picture_positional_tab_variants('margin'))),
        ('proportional-picture-border-mix-ptab-column-unkept', 'a0a904a1f31515d94fb651a6ce7dcbf24345c2295f4049bbb3ca0b2acd1c5bcc',
         (case for case, *_ in picture_position_tab_break_variants('column-unkept'))),
        ('proportional-picture-border-mix-ptab-column-spaces', 'e8e495733b53a714d1bcc9bfa01df505c3b5cc511b5c40afe9a85b3afe13a996',
         (case for case, *_ in picture_position_tab_break_variants('column-spaces'))),
        ('proportional-picture-border-mix-ptab-kept-flow-equal', '9b9a22e2f162219752ed357984cb7c50822e56b8ab257be40dbfd4810a8fa812',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-equal'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-margin-uneven', '724ee69c9f7e3bec4c9031ec7625409a11ab0bf2f3b10197871504c34776d396',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-margin-uneven'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-thin-figure', 'c6acbba05771d30f24b0dddc72535c2042ba34e5b6de4179fa1525c1e24310de',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-thin-figure'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-margin-ascii', 'a9f350df4a1958e66faf67c9d519b9f1cce3db507c0ef529622f3563dcd89ef9',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-margin-ascii'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-margin-indented', '1123b2ddc45f0cc8cad3e6fc274db6a27f6cf109fc0cccc5797662595eedbbd3',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-margin-indented'))),
        ('proportional-picture-border-mix-ptab-kept-flow-left-uneven-indent', 'd7989aacd33c21b50d7ea23ea34090e5512b2fcdab4953cdf1f177ebe8d03091',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-left-uneven-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-single-indent', '3dbae9ef20bf11447fd9992e528383b0f72e2db4feae3987129cb9c8fffbef18',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-single-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-center-uneven-indent', 'ca220445e5c49f3a0e6c2deb96a96762dc2179f466405f619baf4f8d05f4d97c',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-center-uneven-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-uneven-indent', 'b80bdce95d9ba7d34e566f240545e739f84a89530c96d4284b4566a3762fa0dd',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-uneven-indent'))),
        ('proportional-picture-border-mix-ptab-kept-line-right-indent', '04274b4568a2d9582f90adb95b78ee6174367d098518cd9035894a14b62b8bed',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-line-right-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-indent-blanks', 'd6448d4dc6b7efb33a940d2eb970b004a7b25b7d011c6cc2c6e1c61885ec8156',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-indent-blanks'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-indent', 'a97f236ca4410525df694685a9dd7586cfd109f3293bb7c860a1c7e880d97d66',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-ascii-mix', '5c4c8d6acbf52c9f04360aa9fff401b6f3241bcd5cdb3789aae811247cf3237a',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-ascii-mix'))),
        ('proportional-picture-border-mix-ptab-kept-flow-left-space-mix', '3f9dff36a9746b593a25abf16065ff3e9dfca52306b3e81f590a3330df03acfc',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-left-space-mix'))),
        ('proportional-picture-border-mix-ptab-kept-flow-center-ascii-mix', '4e912887c15bf83022b98a99b8cc0aeb9077914288fc1863e834db9c50dfba56',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-center-ascii-mix'))),
        ('proportional-picture-border-mix-ptab-kept-flow-center-indent', 'd00e13fca5ca0447fd31b7f510fc308a8c56bf02e696588961df95cbf4c9ef85',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-center-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-room-mixed', 'e50fc170344dd3e962cd3556dbde22be86cdbb29acfe55377ebb418f912aedf2',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-room-mixed'))),
        ('proportional-picture-border-mix-ptab-kept-flow-wide-mixed', '0e377baa668c842f87598ce12e3bb70b66b7682a6293acf5bc851ae24d2446af',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-wide-mixed'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-spaces', '7ff655032127e14823dab71709c47642bb957fe6c7de5ff05e130f95d35d0c35',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-spaces'))),
        ('proportional-picture-border-mix-ptab-kept-flow-space-controls', '65e84bba10bb5cfd7a737c483577ad6cd69b7ca33765d68d6f548cbed5433228',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-space-controls'))),
        ('proportional-picture-border-mix-ptab-kept-flow-wide-last-typographic-spaces', 'a9bee86b478eb574930a38385ab46d092ba9a3afb11f3f4910aec61d2cf61ed4',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-wide-last-typographic-spaces'))),
        ('proportional-picture-border-mix-ptab-kept-flow-wide-last-unicode-spaces', '800d4056b29655a951dbf4d523ca919a74994f34c17517d0d629cad0a73202e6',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-wide-last-unicode-spaces'))),
        ('proportional-picture-border-mix-ptab-kept-flow-wide-last-indent', 'efc8d84692b80892442d4b0be824dcb6cc9804cc6b8c8247238312a0c6495f25',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-wide-last-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-wide-last-room-blank-length', '3144bef691bb54071d28b1db908525ab60964672bb807c25229166f366bb6574',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-wide-last-room-blank-length'))),
        ('proportional-picture-border-mix-ptab-kept-flow-wide-last-blank-length', '904c67b8979246741dab3ed31fd2bcefb8abc524bb4d49a7b47b0d253a26ebe6',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-wide-last-blank-length'))),
        ('proportional-picture-border-mix-ptab-kept-flow-wide-last-room', 'af01177b84855e46f32c78af8ef812248d31156771de43a626228f885a2a9e61',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-wide-last-room'))),
        ('proportional-picture-border-mix-ptab-kept-flow-wide-last', '361efe162c101f315a6d3256c82d6d0d733a66f391408b5a0d6aac90eb1cc64f',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-wide-last'))),
        ('proportional-picture-border-mix-ptab-kept-flow-reversed', 'ebe13af71dbc96613e46ada678eec1858526f94825496cb9f37187333a7b56f6',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-reversed'))),
        ('proportional-picture-border-mix-ptab-kept-flow-linked', 'b22c55d6ac6389016130bb4355e95b83482f1b9231208ac8f8df6e7f3651ba06',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-linked'))),
        ('proportional-picture-border-mix-ptab-left-flow-keep-widow', '4fcca6e6628ea4a5a41f9833ab9fb1984c549b7c3d3cbe00610d21498b3176d3',
         (case for case, *_ in picture_position_tab_flow_control_variants('left-flow-keep-widow'))),
        ('proportional-picture-border-mix-ptab-kept-flow-breaks', 'd917c2b981cfc1ffa6f40154f9b45eee3a8d56bc44bf3af35fde2d342a149811',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-breaks'))),
        ('proportional-picture-border-mix-ptab-left-breaks', '5422af17fccedd1fcaa6e48fd056bacf05d9bb2a2a37c6ebf0e55f8591597efb',
         (case for case, *_ in picture_position_tab_flow_control_variants('left-breaks'))),
        ('proportional-picture-border-mix-ptab-page-trailing', '21533f64fa98cfa2103f531a2cefb89d97c95c77b11cd5b72376445379004e9c',
         (case for case, *_ in picture_position_tab_flow_control_variants('page-trailing'))),
        ('proportional-picture-border-mix-ptab-column-trailing', '8d202e5f432e35100d507fd3e1a4df6b67ebe0e078c55b5a458a8722742e3fa4',
         (case for case, *_ in picture_position_tab_flow_control_variants('column-trailing'))),
        ('proportional-picture-border-mix-ptab-line', '6054eb408a4e4a07e2242004f14870701db997c1aa67b47a0a18907167c54131',
         (case for case, *_ in picture_position_tab_break_variants('line'))),
        ('proportional-picture-border-mix-ptab-line-edge', '48656e56cf60d425a44ebfaa32d468fab39e28ecc4e99db7c72bad3eaeef8c53',
         (case for case, *_ in picture_position_tab_break_variants('line-edge'))),
        ('proportional-picture-border-mix-ptab-line-edge-indent', 'c80b83aefb86b9a335925646a3ae33f0dbec46c38bf4fcf29943865eab635ae6',
         (case for case, *_ in picture_position_tab_break_variants('line-edge-indent'))),
        ('proportional-picture-border-mix-ptab-line-edge-unequal', 'ccc9dce6e488513708190c7aa48e2b8b16f14f2420bcb15192ed20320ff0ca60',
         (case for case, *_ in picture_position_tab_break_variants('line-edge-unequal'))),
        ('proportional-picture-border-mix-ptab-line-edge-keep-lines-unkept', 'f2a6ed44604f0aaf9e58cdb696b76912e891562b62659535a5f58c9d1bb7c0f5',
         (case for case, *_ in picture_position_tab_break_variants('line-edge-keep-lines-unkept'))),
        ('proportional-picture-border-mix-ptab-line-edge-keep-lines-no-widow', '48efdfcc51d0953a79ae447a22a9795078a335958e6136f5c0a10e61cd405ab1',
         (case for case, *_ in picture_position_tab_break_variants('line-edge-keep-lines-no-widow'))),
        ('proportional-picture-border-mix-ptab-line-edge-keep-lines-no-widow-kept', '9c97dd1963bdbbbcfa1e47d035aa76453b5b80abd73cef544e1bfec5049c749d',
         (case for case, *_ in picture_position_tab_break_variants('line-edge-keep-lines-no-widow-kept'))),
        ('proportional-picture-border-mix-ptab-line-edge-keep-lines', 'a4d25e5c951087a4238fbb2081fc4ef5bbba71349103ac87bf58edb6e90f9493',
         (case for case, *_ in picture_position_tab_break_variants('line-edge-keep-lines'))),
        ('proportional-picture-border-mix-ptab-line-edge-crossed', '878789d9ccf7b71183bd938a47a702df993a02494de52370fa15d18f64a8ea2f',
         (case for case, *_ in picture_position_tab_break_variants('line-edge-crossed'))),
        ('proportional-picture-border-mix-ptab-line-edge-unequal-indent', '853894209215f456287c60a7c105e606a33d4693359c8de86e03b333c354e0ea',
         (case for case, *_ in picture_position_tab_break_variants('line-edge-unequal-indent'))),
        ('proportional-picture-border-mix-ptab-line-edge-unkept', '601f8d3fa89b8f779d56a9d4c5b49d6de94d54940b0fe1dcaa0a220967038930',
         (case for case, *_ in picture_position_tab_break_variants('line-edge-unkept'))),
        ('proportional-picture-border-mix-ptab-line-single', 'cb642f325e2dcff958c975936a479bf01f7a2a321f4775dae7983e025b364b28',
         (case for case, *_ in picture_position_tab_break_variants('line-single'))),
        ('proportional-picture-border-mix-ptab-line-unkept', 'f6c0a98158e0f03f53bfccb17427ef1096d706860d4c58065eacce368c98040a',
         (case for case, *_ in picture_position_tab_break_variants('line-unkept'))),
        ('proportional-picture-border-mix-ptab-roomy-line', 'e250b86c0df8c7ca20ab504a65a8b7b034875d15d8c830862220024178c931dc',
         (case for case, *_ in picture_position_tab_break_variants('roomy-line'))),
        ('proportional-picture-border-mix-ptab-line-edge-narrow-keep-lines', '236a0be8af84ee7af7560f0a471b5f2d2a3532ac20520ecabccb5009a36599c4',
         (case for case, *_ in picture_position_tab_line_space_variants('line-edge-narrow-keep-lines'))),
        ('proportional-picture-border-mix-ptab-line-edge-keep-lines-spaces', '48313c76258ac82d600c5869b0579d1d25a24077562890bb2ad6e364153be326',
         (case for case, *_ in picture_position_tab_line_space_variants('line-edge-keep-lines-spaces'))),
        ('proportional-picture-border-mix-ptab-roomy-line-spaces', '4ec4ff9a89d7902f2bd0e56f8ceea268bc1d38df1c84381d6135a20f051da649',
         (case for case, *_ in picture_position_tab_line_space_variants())),
        ('proportional-picture-border-mix-ptab-page', '5258acd8f8b3280787f71e894481754875dbaaefce723598dbe6a886bfb377d6',
         (case for case, *_ in picture_position_tab_break_variants('page'))),
        ('proportional-picture-border-mix-ptab-page-single', '53ce4af18f65fa28e994f7b038545b9ae9ba28eeb068f7b750fc47585d785301',
         (case for case, *_ in picture_position_tab_break_variants('page-single'))),
        ('proportional-picture-border-mix-ptab-page-unkept', '022c5f32994dd79a8306c31b551e46aed8a6b78238fa0895b6e650a3338cc9d5',
         (case for case, *_ in picture_position_tab_break_variants('page-unkept'))),
        ("proportional-picture-border-mix-spaced-tab-text", "1eca747c4eac36382abf96d10edc6006a7a97e459d0e031b55bd27b8767b7782",
         (case for case, *_ in fixed_picture_spaced_tab_variants())),
        ("proportional-picture-border-mix-signed-picture", "95a2f0356f2916cf81b809b19cec9645a947a18470d3de0d753c4b1205cd4f08",
         (case for case, *_ in fixed_picture_signed_tab_variants())),
        ('proportional-picture-border-mix-tab-words', '456bc4d8e773fbc90eb4dd7f18dc3b02b76ceb3e8bdad8e7fbb462ad84eb0869',
         (case for case, *_ in fixed_picture_long_aligned_tab_variants())),
        ('proportional-picture-border-mix-integer-picture', 'd9ebcf0969f3734fdc7488b1949fe477cbef055605901a5f42aa5f8972f1c093',
         (case for case, *_ in fixed_picture_numeric_tab_variants('1200'))),
        ('proportional-picture-border-mix-decimal-picture', 'cdb6404593d060759ec499d70884b2c5741e4ac75268ffbcd53489d50e07eecf',
         (case for case, *_ in fixed_picture_numeric_tab_variants('12.50'))),
        ('proportional-picture-border-mix-roomy-tab', 'f75c8050776166009126475940796c7fac7567f54bc4340789067bc9c1db6cc6',
         (case for case, *_ in fixed_picture_roomy_aligned_tab_variants())),
        ('proportional-picture-border-mix-indented-tabs', 'debf437a2d540c0c113e1bcafc8e2a1484922b1e1beb19c858b3990715fe6c3b',
         (case for case, *_ in fixed_picture_indented_tab_variants())),
        ('proportional-picture-border-mix-aligned-tabs', '1337ad39b9542795cf7934afff409056e77db7638d8f2aa3d2cc0eee35e949b4',
         (case for case, *_ in fixed_picture_aligned_tab_variants())),
        ('proportional-picture-border-mix-left-tab-edge', 'e49a7888ffff8881a07bc5b49fd3cca342d9aad3c4158a73badb5bd92944f597',
         (case for case, *_ in fixed_picture_left_tab_edge_variants())),
        ('proportional-picture-border-mix-tab-stop', '49862632877fb8f3b808e4d0a48ca705908fdd4b0e6ded6174a3f62f8711c620',
         (case for case, *_ in fixed_picture_tab_before_break_variants(True))),
        ('proportional-picture-border-mix-tab-keep', 'e281c3abf0641233ab1269db10c65eb3e8111fd449b65744cbb775ccd7e31d0f',
         (case for case, *_ in fixed_picture_tab_before_break_variants(False))),
        ('proportional-picture-border-mix-pre-pic-tail', 'c6a06e8e517b6060ee801f2d7823b4b0f9517da089d2b28e504a36c6084c96ea',
         (case for case, *_ in fixed_picture_before_successor_variants())),
        ('proportional-picture-border-mix-tall-successor', 'b4a9e842248827a48de5819a24a3e193f3371fed7c4d129236324f45663d7004',
         (case for case, *_ in fixed_picture_tall_successor_variants())),
        ('proportional-picture-border-mix-combined-keeps', 'f56fce7ba844570ecead6fb79a24d333866bd22892d082d109ea2316d8efdb03',
         (case for case, *_ in fixed_picture_combined_keep_variants())),
        ('proportional-picture-border-mix-keep-next-edge', '12c486a0929b9df61d0ba9468c2c1d24dc28c505fbdf432ca5c8152749b7c5cd',
         (case for case, *_ in keep_next_fixed_picture_break_position_variants())),
        ('proportional-picture-border-mix-fixed-keep-next', 'ecbfd5a75a53799ffba8229f76da138e99cb8f27b22eb8d7917691ecac6b2337',
         (case for case, *_ in keep_next_fixed_picture_break_variants())),
        ('proportional-picture-border-mix-repeat-fixed-columns', 'cdbcba192cf548fb8d983f0978daf11ea92d5991d051c9faa2d8dd3a5f0f9d30',
         (case for case, *_ in repeated_fixed_picture_column_break_variants())),
        ('proportional-picture-border-mix-fixed-widow-off', '5cf8ac8172063dafbeeee8d280256ad140c78763ac84bf1c12c85696756c58ec',
         (case for case, *_ in no_widow_fixed_picture_break_variants())),
        ('proportional-picture-border-mix-after-leading', '07c693b109d7899ab000dd9f7f27a48a4e36c5e51229b0da420ef0a229f507cd',
         (case for case, *_ in after_leading_fixed_picture_break_variants())),
        ('proportional-picture-border-mix-wide-single', '0bb81d2c2da86fd426763b874f6443ff01c98d4e81f3f40e3d4fc23c271246ce',
         (case for case, *_ in fixed_picture_wide_first_column_break_variants())),
        ('proportional-picture-border-mix-kept-uniform', 'df72ff534ebb8ce79ec3fc11db7eaf2b5f74efa2908cd096a49b4880edb0f1a1',
         (case for case, *_ in fixed_picture_kept_layout_variants(True))),
        ('proportional-picture-border-mix-kept-layouts', '61ab6b1b3a1ac8f38e7f7f7612f1b3cb1fd3448b4a0c78b899c01c6a5feca46c',
         (case for case, *_ in fixed_picture_kept_layout_variants(False))),
        ('proportional-picture-border-mix-unequal-plain', '17bc50935af4bd4db4c9a0c19fc0668d1459a990e519e86c78394dbf06a98448',
         (case for case, *_ in unequal_fixed_picture_column_break_variants(False))),
        ('proportional-picture-border-mix-unequal-kept', '077bc629eebf9f174f590e2ae51a2d0f7e8b7cd8f7ea298d3d3c20c2f1023213',
         (case for case, *_ in unequal_fixed_picture_column_break_variants(True))),
        ('proportional-picture-border-mix-unequal-boundary', '756c16a85d9dcff4396e281c9e96ded7d6d2de8e8d0266f5ec5c9bd2bbfbbfb3',
         (case for case, *_ in unequal_fixed_picture_boundary_variants())),
        ('proportional-picture-border-mix-unequal-min', '3756a4be1cfff93d6f9e919f738790d8e54a53dff21ee41ee04d9f6b6351b851',
         (case for case, *_ in unequal_minimum_picture_break_variants())),
        ('proportional-picture-border-mix-unequal-exact', '8b7f5dd8d335d399f889790ee03e458f12adbb1f5fd05265a7d154cfe02d3aac',
         (case for case, *_ in unequal_exact_picture_break_variants())),
        ('proportional-picture-border-mix-unequal-tight', '0c9e8cd9779215600ee609e5cc9215e87ad4faa9eae25a95eb85f22caa9b99a1',
         (case for case, *_ in unequal_short_fixed_picture_break_variants())),
        ('proportional-picture-border-mix-fixed-edge', '47b560a7dbd66819ea82db76cb3a3ff902b4ff08eeaf4dbcf369655dbbc04a26',
         (case for case, *_ in fixed_picture_break_boundary_variants())),
        ('proportional-picture-border-mix-minimum-pairs', 'e8df5d3405477fae02b13cc866a83498d8856d950a652bcd39fe7d5462368bb8',
         (case for case, *_ in minimum_mixed_picture_break_variants())),
        ('proportional-picture-border-mix-exact-pairs', '6f4abb457be9dc6941509a2060007593efd2a3acd5509b9a2c08b36b01a50a82',
         (case for case, *_ in exact_mixed_picture_break_variants())),
        ('proportional-picture-border-mix-small-fixed', '3697a38cd26dfb5560b91f179f0ff708ecc9c90a0fe562cb9648e440b5cd5b74',
         (case for case, *_ in small_exact_mixed_picture_break_variants())),
        ('proportional-picture-border-mix-align-fit', 'aa0ebaac4e9464a0f34531a4b7c28b0224cf366366c6788b7e0df00e9b809226',
         (case for case, *_ in opening_text_alignment_boundary_variants())),
        ('proportional-picture-border-mix-align-edge', '89937b95e7d4e0b39c552d844dd01b518efc46295f1b95358eb0703a92bd0938',
         (case for case, *_ in mixed_picture_alignment_boundary_variants())),
        ('proportional-picture-border-mix-align-small', 'b8f2748cd787bdec9ce3bcbc8bb9289e1c4722cb5850b62e3b07eaa8e7639274',
         (case for case, *_ in small_mixed_picture_alignment_variants())),
        ('proportional-picture-border-mix-align-split', 'cc741c870ade0d7e6a029a682b08833041ac6db63a046762f505288f043a7c46',
         (case for case, *_ in separated_mixed_picture_alignment_variants())),
        ('proportional-picture-border-mix-align-flow', 'adb21b126d27a4808f16eedb37093f134e84c33e8dbbd4ef63dd690e0191094a',
         (case for case, *_ in mixed_picture_alignment_variants())),
        ('proportional-picture-border-mix-open-gap', 'debb2351880c8594f0bde21db1eb86927e9d17c5b8c1df11c2e1a0c648fcbe7c',
         (case for case, *_ in picture_opening_padding_variants())),
        ('proportional-picture-border-mix-kept-gap', 'e033f3780ffd8d1010fd07e0ead3a081c599bc9d4abe45f67d23c45f895fbfa4',
         (case for case, *_ in kept_alternating_picture_padding_variants())),
        ('proportional-picture-border-mix-split-gap', 'ad895d6eb1bf67c305e1d2a70f3c6605238064fc059666e645d94fbf6c375bb2',
         (case for case, *_ in separated_alternating_picture_padding_variants())),
        ('proportional-picture-border-mix-alt-gap', '5358acd95c6ee26d244b80953ffe8514c01d069d13ebe937cccb5de3bb8d5e19',
         (case for case, *_ in alternating_picture_padding_variants())),
        ('proportional-picture-border-mix-gap-probe', '0ac743e599ee64ca8d36159c061ec1c089fdcd7a0a35be70bca99251e4d63b48',
         (case for case, *_ in mixed_picture_padding_transition_variants())),
        ('proportional-picture-border-mix-gap-max', '86b4bfea3b2aa0230b4962ccc952f0dabc648a8dbe9c6c8acc1a83bd44d41d75',
         (case for case, *_ in mixed_picture_maximum_padding_variants())),
        ('proportional-picture-border-mix-gap-edge', '18f79dde380e5d86bc158c55a7a45d273b7b4cdb1bdda68dde95fabcc8e1dd44',
         (case for case, *_ in mixed_picture_padding_boundary_variants())),
        ('proportional-picture-border-mix-gap-kept', '4b1d4686813d0c074a0b11a42c08ef15e65c830e64541b166cbd45a9d283f344',
         (case for case, *_ in kept_mixed_picture_padding_variants())),
        ('proportional-picture-border-mix-gap-controls', '36a1d8ace20472318310ce244767224b771404296a5ca97e43e3dd479e349d21',
         (case for case, *_ in mixed_picture_padding_variants())),
        ('proportional-picture-border-mix-alt-edge', 'bee739a6b86d9185e436ffa9d69e0d85ce698e8299fe563f36ea1e0d5e48664e',
         (case for case, *_ in separated_alternating_picture_boundary_variants())),
        ('proportional-picture-border-mix-alt-kept', '8349cdd66bcfb670959664433a06f16bf525910d85e932aa47608883cde9433e',
         (case for case, *_ in kept_separated_alternating_picture_variants())),
        ('proportional-picture-border-mix-alt-split', '3f038b9ba74b8339f3d832b31bf4b4839f815cb764000b322cf681bc39bf79a0',
         (case for case, *_ in separated_alternating_picture_variants())),
        ('proportional-picture-border-mix-separated-keep-width', '4a819bc69a133988d8bb8aa20108fbfa8dff6d5aece110e9219cb0c5cf8cd75d',
         (case for case, *_ in separated_picture_keep_width_variants())),
        ('proportional-picture-border-mix-separated-keep-boundary', 'be9aff28a7e200411fde471bea22c559a6df411f58cf7aedbbc2e29d9292b1cd',
         (case for case, *_ in picture_separated_keep_boundary_variants())),
        ('proportional-picture-border-mix-separated-kept', 'd7ce4c75166720807884d0b1980cf4374f1e78477c450cd0cc50466ace5bcfd4',
         (case for case, *_ in picture_separated_kept_variants())),
        ('proportional-picture-border-mix-separated-widow-off', '7ce39c644d65f3e9c68f962a051ba76ce19af63f8871a0c4ae460cfc6077d7b0',
         (case for case, *_ in picture_separated_widow_off_variants())),
        ('proportional-picture-border-mix-widow-off', '49da3e71c7107be9a5499229949f6a1d29ed52b2cf924a002016aff33d087ad0',
         (case for case, *_ in mixed_picture_widow_off_variants())),
        ('proportional-picture-border-mix-keep-text-prefix', '8fb7bc40ffecc16dcecd4518c54f2e4c04497af893851378522fbde95d87629b',
         (case for case, *_ in mixed_picture_keep_text_prefix_variants())),
        ('proportional-picture-border-mix-leading-join', '20b77dca6a70c392faafd5db4ce111badef046d7a54d6a64aad8f2d626120c51',
         (case for case, *_ in mixed_picture_leading_join_variants())),
        ('proportional-picture-border-mix-keep-boundary', '23ca3f3d551111c3c6655dbeb980eda2070b47fddca42b49595b71102533b06c',
         (case for case, *_ in mixed_picture_keep_boundary_variants())),
        ('proportional-picture-border-mix-pagination-equal', 'c51f42bc0d68d0c0694939bdd106f616287d43fed9e649caeb6ef699aed1706d',
         (case for case, *_ in equal_column_mixed_picture_pagination_variants())),
        ('proportional-picture-border-mix-keep', '17145f5518edde14fd6c2440ce1cf3fcad4f331df3276ef01cc7ff104dbfd965',
         (case for case, *_ in mixed_picture_keep_variants())),
        ('proportional-picture-border-mix-equal-triple', '574da74c7a3bf43db6e5ba9b564a5d5fa2bc6748048e8024cc550087cf67397a',
         (case for case, *_ in equal_column_alternating_picture_break_variants())),
        ('proportional-picture-border-mix-equal', '9a536cec8ce730977ce32ffee94966b1d2030a62c9940bf27447234d18b66745',
         (case for case, *_ in equal_column_mixed_picture_break_variants())),
        ('proportional-picture-border-chain-tail', 'b129e9f5f5cca097d3f2593ca22efa48bc65984f2a97f0ccefbc662028554f8d',
         (case for case, _, _ in consecutive_inline_picture_column_border_variants())),
        ('proportional-picture-border-chain-lead', '219ddb43ef37919133f60f4fefcda3eb1828dde338a9156d6bb81e9b50499b63',
         (case for case, _, _ in consecutive_leading_picture_column_border_variants())),
    )
    from generate_windows_picture_tab_run_boundaries import run_boundary_cases

    print_layout_captures = (
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-medium-math-para-end-split', '0e8e526cb394c2eb6b7576fa97d398e622a9bf77c7d1e898696a5ab9045ea0ff',
         run_boundary_cases('kept-tab-ideo-medium-math-para-end', 'split')),
        ('proportional-picture-border-mix-ptab-kept-tab-punctuation-ideo-para-end-split', 'f6909945ca9e8c7cfca294db4c694d55f60f0033c5ce66156a4a201ac649df24',
         run_boundary_cases('kept-tab-punctuation-ideo-para-end', 'split')),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-sixth-para-end-split', 'bdd8c8b9a11f4f76fad5a8ed49f47c2189c0ac425b16717808fe677e5e7aab88',
         run_boundary_cases('kept-tab-ideo-sixth-para-end', 'split')),
        ('proportional-picture-border-mix-ptab-kept-tab-third-double-para-end-split', '2914afe234a79b0fa93838a72a79bff5e53ef6231c3d2aef1e1c1ca78145a43e',
         run_boundary_cases('kept-tab-third-double-para-end', 'split')),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-medium-math-para-end-styled', '4e8e2b313d3a394f2490a5cefd719fc4734d9aec7bf359ba6840cae48057e108',
         run_boundary_cases('kept-tab-ideo-medium-math-para-end', 'styled')),
        ('proportional-picture-border-mix-ptab-kept-tab-punctuation-ideo-para-end-styled', '78b732ee324c6323b43e2f0e2068c42d2bea71e544f6681cc462d7b98dcf64a3',
         run_boundary_cases('kept-tab-punctuation-ideo-para-end', 'styled')),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-fig-para-end-styled', '333366b33e99f085c69eded0b3cc08e30194bda33b4aa8dee33084ac88085926',
         run_boundary_cases('kept-tab-ideo-fig-para-end', 'styled')),
        ('proportional-picture-border-mix-ptab-kept-tab-hair-ideo-para-end-styled', '5fcd99a0673cf79b4341f69ee573c7639fd1f0b71505e0f2daee147d9bd561bf',
         run_boundary_cases('kept-tab-hair-ideo-para-end', 'styled')),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-medium-math-para-end-bookmark', '7fa98b3b77e151d58629851042fd3ac8812a93851b4913636d17a5f938f77ec6',
         run_boundary_cases('kept-tab-ideo-medium-math-para-end', 'bookmark')),
        ('proportional-picture-border-mix-ptab-kept-tab-punctuation-ideo-para-end-bookmark', '00e162332ce7f493d8586e76951e7ff49c39df0bd1b757b342f94f23ecc7b7d3',
         run_boundary_cases('kept-tab-punctuation-ideo-para-end', 'bookmark')),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-sixth-para-end-bookmark', 'e98c07f17dd812f87159c591e8d3e59bdee4d84727742d7d4a858135cfdafc9c',
         run_boundary_cases('kept-tab-ideo-sixth-para-end', 'bookmark')),
        ('proportional-picture-border-mix-ptab-kept-tab-third-double-para-end-bookmark', '1418617f7e0140bc3a46e165c38a7726d463cdf0957b18aabf39af39bd264c8f',
         run_boundary_cases('kept-tab-third-double-para-end', 'bookmark')),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-medium-math-para-end-small', 'f554ae22c7b46eef92210d231ec8f1d86e8c511964d1137bc4b480c42587a9c7',
         run_boundary_cases('kept-tab-ideo-medium-math-para-end', 'small')),
        ('proportional-picture-border-mix-ptab-kept-tab-punctuation-ideo-para-end-small', 'a453e89871bca30fbaf89800dae3f3d8691becfaec7c0e85e36ad587fe6baeb0',
         run_boundary_cases('kept-tab-punctuation-ideo-para-end', 'small')),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-medium-math-para-end-large', '0b4bb561e76b521496cbe0efbcb5f2e6f761b6eaf9330d4c03a0e374e65e6cb1',
         run_boundary_cases('kept-tab-ideo-medium-math-para-end', 'large')),
        ('proportional-picture-border-mix-ptab-kept-tab-punctuation-ideo-para-end-large', '5b52b4c4ed1d65f323599ce438bd1f0ffbbd7c20651e4aac160b3092a254fb07',
         run_boundary_cases('kept-tab-punctuation-ideo-para-end', 'large')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-split', '4d46429b777df831670fa67d7e126f2c71360d16a3a665ce00a97721a1657024',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'split')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-split', 'd65545feb70dfc4246e01736a47d1552e4e919ddfcde8dd6cbb0eb0fd7afc071',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'split')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-split', '155a3578db67977726c01ce17b1bf6f5d8c7a215c54df843467c6a06ccebcf03',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'split')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-split', '97eb0f20875792470eae76f050a8954ae680662a8e35b4d394ec4b8d7f962e09',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'split')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-split', '0606618319d787e0881b61767f930768b70e59ee0cdc1daf23d05a0eb387111b',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'split')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-split', 'c7e6c4ef12b207d01229c1d8d8e3ac12547c30b2360100145acfef7496e2ed26',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'split')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-bookmark', '0c57d71488eeb89ae7b2e5cd1c0e85e9950c91d23ce4144881158fcf867fded8',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'bookmark')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-bookmark', 'e58593357e1d91dfd544e4017175bf396d047fb2a40dbad49de33072b8370b04',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'bookmark')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-bookmark', 'acb817bf7886eaaddfc9991b32ee22830f065fa40b58362e031b0e3a92e5da84',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'bookmark')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-bookmark', '0ff3fb5bfd04fed14829ace757ee0e6fdc3ae177b05e4b8953c56b74d3370ce7',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'bookmark')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-bookmark', 'd3ba74810bb849f636a6f3d84bccb69ac36c6130d0b7d3773096876620401898',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'bookmark')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-bookmark', '40ae1d0304f02ce162e8b2266801d03129a36e079ebba5aee4b81cfe975742fd',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'bookmark')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-small', 'f49120a2c1358817a8396356f05f130b2e04cfd24db8c076fbf5d3f0de2d2122',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'small')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-small', '2dccaddac40c622291a5f047a56ac99b758c4b49899b8f27947a39069b855421',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'small')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-small', 'e3a564b1e295d68d418c0458edafca0f3de63207fa340fab13b7619184b12e9c',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'small')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-small', 'd444e1ea0a7030cc4467478f22e531fb841ebbfee8fd0ed603d6e3a05060039c',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'small')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-small', 'f38273258959eeb6c113b6bb86202aee1d1294379b20caaa793bb9766e4d33d1',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'small')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-small', 'd074b6446f424060d6a3f42936e0753b3ac1473f02c740e5f786a161e0b4fd2e',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'small')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-large', 'c008a76f2a81df876d5e9987190f6d1631e72593c565b48ce0c6662be2145995',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'large')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-large', '1500741674d9540737f0054089fe9e8437afeb2b32fee45ff5776d0520abf201',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'large')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-large', '1e06258ac22063ae0a774625855ea2bd14bb1fdfc42ba028b0e8098536c5e471',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'large')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-large', 'd2e5577f9a8890def42b01cf51fd6056b8a87e8ebb0c34ff3950855638816e83',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'large')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-large', '43a51d409a61c5404f43c7440c2c3d78402324c0c26e1e6c1ef594b5a1f1fedc',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'large')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-large', 'a77c4c2e10b9c27db6ad993ad68467823d0ced7a21f2c1e84c6a1b83d9a7ccbd',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'large')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-hyperlink', '7f3e413b673bee6f39eca6e96696e2740023f9f04e147ea0a1fcdbf7c73584a1',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'hyperlink')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-hyperlink', '9a1b1c7c3ed65634782e308be41fcc87b817748a3fcc6e53d6b47aabb5b1b37b',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'hyperlink')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-hyperlink', 'cf4ef927f0ccbcc7dea9ce6c6b43b54fbc7ca089a7c49344a8d55fd10123bb38',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'hyperlink')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-hyperlink', 'a088740f07286e4da74f9189f91c3457f016addb7804b8d5cc2d914ce0f903bb',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'hyperlink')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-hyperlink', '521e7b42f7513560d08f878b571d89ac4e5cccca00be3cd31776ddb3bec9d653',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'hyperlink')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-hyperlink', '2b1e976038575e22e871f571ec348399e169d830a24a541186209cc6b22ecede',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'hyperlink')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-content-control', 'a3ec8815189da00fc9e69b7876cd5e435fd33414ff0c9fb5877414aca5c2e728',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'content-control')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-content-control', '6323d9214497cd81f1163f943fd1e1a967986b5df8d271da1c1708863c8ab250',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'content-control')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-content-control', 'a05d437e6fa8749c0b4cb9c50a0bf033ffc935021a45cd52aadfc09fe03ce324',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'content-control')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-content-control', 'd058a4cb7fd0bad6b90441458cf7679443a85ffd82caf84328a84030cbc3823c',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'content-control')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-content-control', '22d498b289989308115ab0f7417d7b5b52efb26838733968a5c30c778be682c8',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'content-control')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-content-control', '3acf4055bbba884facdbfe37a4386b8199e63e141383bac59e40fd3f392cf001',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'content-control')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-link-break', '3e5eeb4791b8f03b799ba7af7ed9c295fc33d71e74425040fdd0b67a93243e4e',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'link-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-link-break', 'eac51b886b4a898eb7691c2314fc9c3b8182731928c94f5444561f4d7b7fe720',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'link-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-link-break', '12424335cf33f0ba94264afe60d699554caa6bfca31e7ba9dd39ef18b55e30d6',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'link-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-link-break', '4d1f40d065ff8ac4a808936d2117413cde25f764905ff56a8a13af63e5b81da1',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'link-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-link-break', '935499906f2faa24741b21faa0b619e9da89b2a919a835a8116b4438bbf4f7af',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'link-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-link-break', '981d60788b8a87a41d6a7820fce9dbe7e2bbafe41d6a0f76ddc6d69d6c9baeb5',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'link-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-sdt-break', '9dd2a1d96b809f8d8d60d360866dc04cbc3adb22addcd127f601102b84d64865',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'sdt-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-sdt-break', '580d04d766a9053560ca3ca7e2730ba514c739bbf672566a08a7d706ec9f86be',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'sdt-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-sdt-break', '6074534f1e75008d58cd99d763e445aeaf49360ff0d8c6ffea3de8fe902e049f',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'sdt-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-sdt-break', '0b26eddce5bc79cc8f11922b7f7d6817a482a2a8ed69b27c9496e0e3133f7784',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'sdt-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-sdt-break', '17071bf7519d589336358ed11801014ef46de2f690502544cac7ae5f93cada49',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'sdt-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-sdt-break', 'a3839c74696a719ba5ec306e21a64ad54fc06493d8395c2f3cb92669b823b5a6',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'sdt-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-link-sdt', '3c9d997e78c75eaa443501e311cbe0c9308b817a44eadae7e8ae5e95aedc7cf1',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'link-sdt')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-link-sdt', '182d2914cf3ab0f40b8d8633b0b96c5798171123a8badf12d5c5b7a274e3c7e0',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'link-sdt')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-link-sdt', 'e8f2d04f53f4d4e8683883a2150448859e99d24b3274861bdd78d49fa5724dfe',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'link-sdt')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-link-sdt', '125d140eb8c319b0d1abc7b2251b4d7e4d5a58eec6ddcb8352c49f04325dac71',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'link-sdt')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-link-sdt', '04dddd787016bff9546c234534d8dacde39ae827b6d72bb1e1e08c14abac7f35',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'link-sdt')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-link-sdt', 'e699ca68aa05da6409e74deb48dbb46b22b41b7955f95c95284d3664ec627cb0',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'link-sdt')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-sdt-link', '9fac6d56a3362b2a00632d463ea2b7cbce1515fea3a976a403280da44f781f20',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'sdt-link')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-sdt-link', '47d978d84957853a8476af75c92c7631c074bd662b42ae900bce5ef5a30bf719',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'sdt-link')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-sdt-link', '9309cc8868d893ac09faffca5ed8ac2816173b57f84c2a7703b4745f301d9267',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'sdt-link')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-sdt-link', '1cabc85cb739310fcfef135aa370589e0a0c672a93e466910ac1024d9bc12f22',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'sdt-link')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-sdt-link', '112b3382a1c9666b3199e5ef27c5006e2d85ea01e3648dc6ee24473ebd89f78d',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'sdt-link')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-sdt-link', '6fae9c110d6ec07256976870fd58cf2e6c207027eb8f490b9df43f5731bdc396',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'sdt-link')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-ins-break', '21cb43ef52026598629fe341f38333a879118fc5549918a87fd9ef008245c008',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'ins-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-ins-break', 'dbe72547df30fa75986d9779b5cd41312d4944ee59ee464af84dd39fe54f96e0',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'ins-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-ins-break', '233367cdbbe633db044877db2f58220d6d0b0d01f16c010228d03bb1a1fb4a33',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'ins-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-ins-break', '4115be094d9fe6a1fabb7eac8d85088b75669ead38d11f1ef30600bddfe78678',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'ins-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-ins-break', 'c961f37eb08c6bf7b1ccd8058fc012119d9228709e87d36e5aeaab9709cb4405',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'ins-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-ins-break', '5d24ce970b5d94ee7da8e73c7062d40520169ec1eadb0dc4dc58b14302c782f2',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'ins-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-del-space', '03f62a9d0a980de3c281abc301cf8f35dec7d6e7f4b49ba4b97651e89a425c23',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'del-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-del-space', '597186e89eae0dbd3956d21bfd847f3ac3ec7370f562099d5214f09b551a7bc8',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'del-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-del-space', '1d9fda303e13675b48552463845daf1b09d043f85e0f6faa356de9d31a541d84',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'del-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-del-space', 'b18f7ae3a1a9c28d4012960b1794d6b44addda29142c83ac38c442cd7c2c438e',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'del-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-del-space', 'afdc518fbc24e7384884826091264e6e21c2c8d8646bd2d7e905a94c334f0c9b',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'del-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-del-space', 'b6bd27457984e29ec7b1eb5658bb6f6ee562ed194944f76011f66aaffea9b50d',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'del-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-orig-ins-space', '33dede4ed5a9057b9f9b358f30e6b79f56d5db181d0d94ed61fff3a6229dc2c0',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'orig-ins-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-orig-ins-space', '62bfa642c9316197e7c64843fa3648e27030644318bd4fe75c46ad531746b1c7',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'orig-ins-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-orig-ins-space', '25491dcabeb8ae059c40649f13aa9c9496b37e8cb846623e719a2bce5ee8e81b',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'orig-ins-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-orig-ins-space', '0a8dc5d81e965df960a341dbe6bc6b1f1f30d414e21544b64ca5cf3cf1decc27',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'orig-ins-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-orig-ins-space', '375e7e0b4b3483754229effe1be5d3260f615ea7490c535adbc0c17b682ac00b',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'orig-ins-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-orig-ins-space', 'efbe86bfce9c9c0925745ce044e82ddced292ed087fb98e629651890010f85d4',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'orig-ins-space')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-orig-del-break', 'be3aa511e9794a88a913b6446f4f11bb4c0de43b250c4cf80f9d41d0dfc39ab7',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'orig-del-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-orig-del-break', 'caa54029ed51d3fb6b3939c965b1bbbbca679a77311260f3a2c0a115746d9161',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'orig-del-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-orig-del-break', '138a7a91f55b72acf4781c7576b4176670127301954de1f483cf070f2fb6607c',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'orig-del-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-orig-del-break', 'd08866ed2bd97f5da2a50e482e8461c41dfb9f59364bf15453eb1c6ecd1165fb',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'orig-del-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-orig-del-break', 'b5c02e0947af966dbdc98e1b04b801f4622de1f7f67710923043c07a4d49f5e9',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'orig-del-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-orig-del-break', 'b52f5f8d216803825ea16bcd6217033a74ec64440408e6af6f01ffa8b115eb5d',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'orig-del-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-move-from-break', '16d35b018799706ef8a98eca73b5db3a52a7aba485648c01cb7db2629210dde2',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'move-from-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-move-from-break', '44ea69b0499689770dd592c03d3f9479cf845f00a78863c495de606b18266fe3',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'move-from-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-move-from-break', '39be995d959df75834d44aaed98ccf8f08763606f4da13a80e668a2ed993aac1',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'move-from-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-move-from-break', '7e20a1fa778a544de9c371c44022965b212853c029dc2b32a03683d00ac4c73d',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'move-from-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-move-from-break', '96029f409518d9f503b6d9900b8d370cc21d755c6e40ee24066677c00544ef80',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'move-from-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-move-from-break', 'c88a49bddbb7b9b3ce9e66d1bbda560f4046c187f146a5f5e5f3c512baad03b4',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'move-from-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-move-to-break', '6f1d3152fbf8cbd5340a55e13f7de7dfda20f371ff092436a1714f0515548708',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'move-to-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-move-to-break', '7e26c10611235e9ba842ac408edf6846a9246ce222c16a5a1920735ad9ba7a46',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'move-to-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-move-to-break', '920f17efcbac85c32f5d875a85db509b50d97c0575abf1f6161f2ae5fdf8c5ff',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'move-to-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-move-to-break', 'a2418b9549d97dd8dfdcea77826fb711024aa07176580ecfa0da792fbea90fa4',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'move-to-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-move-to-break', 'ef214b0f6e9878070f7b0a8b159cfd054eb7925fb6c82d8e9b1f35d98cb68047',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'move-to-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-move-to-break', 'afb76dd56e607f6f2206bc33b94effbf644e94c654e973dc2cb7fe449c726b4f',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'move-to-break')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-view-del', 'e263f87c83d50136cd5af657de19c8c2972b37fafc6d140307ca16e9ca1d49b2',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'view-del')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-view-del', 'd6b9a8f5472eadbecd66b14e0a567d821a099a0f8b15161bbc7a5747655e8ce5',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'view-del')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-view-del', 'b6bd220b1ff590be8e1b8578fc9f3ac820906e841c418305e53c4b187dcd18f3',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'view-del')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-view-del', 'faf150134882db8f85a6c66ffc62f4fe90229aecf37ace9d1a08895ff99f31e2',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'view-del')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-view-del', 'e2afe3755d7dc8f8048bda1cd0bb723cf8ead838179a79ea918033d64af8a6d1',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'view-del')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-view-del', 'f90b831ebb302129a08be2fbd0c84737f3ee4a6eec3db7840fd052b3d455b260',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'view-del')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-view-move', 'f7133a1092d6ade5cd67217d41ed651cface40fb7774de330cd31a3232b7c7a9',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'view-move')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-view-move', 'a0a22935896e8cd66003857a9a28b9b325a74800d6d847c5c11ad9be7e981675',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'view-move')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-view-move', 'eaa9cbcb8dac023dad5471fb0281ca62dcc1ccbcae931240baefa4bf304ca4f4',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'view-move')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-view-move', '3bda71bb93cbd7d572a819e9ed23550903c97fda759e54cd217d3d0333a0a5be',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'view-move')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-view-move', 'd1f482d2cdfec5780f88be157dc241d5d22c5b814620ecff4bcee4a48aa82eef',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'view-move')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-view-move', '5a2d2047b0825cea50a782ffc3e5b3c630660078f54c5f3df73dff034b3b3329',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'view-move')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-link-ins', 'e5945a01b32037805ba68a8e2696588b75c1b44765acba15e32043ed6d164c6d',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'link-ins')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-link-ins', '54dc1478b580e8c335a14178ff9430c0448405a73397713f8366838736942014',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'link-ins')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-link-ins', 'b30bc9a139e2797101ad6a2c82060e9c95caf60527fe527945d8581723dc833c',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'link-ins')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-link-ins', 'b1032252306db8811081236ed1c4d0f079939b22d9215dd2472487a832de34f5',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'link-ins')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-sdt-del', '7b02bf53532f6908167e3423cc88a38fa8cd4f54a9bd0b89b254928d0431887a',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'sdt-del')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-sdt-del', 'bee38dee787ad233da19075ecc6ede54110827fc135ae26dae1d7d45d2298925',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'sdt-del')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-sdt-del', '507b10a8278f0a0716db9009f64112b828ebe09c02c9431ecc7e849e20e0286f',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'sdt-del')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-sdt-del', '0c6a6ca4c6ca22baae203bbd5ef0b13cf6fcdcf9387cf8005ee52818a8484472',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'sdt-del')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-rev-old', '400683636aff0f0c95656ae55d625d431f895e4d109bbaa148f82340dec960a2',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'rev-old')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-rev-old', '935d5e3c66d05d2f4e2dfe357ac15429ce6dad54e3a1235f8d3f5324749ad0c3',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'rev-old')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-rev-old', 'c59cb08fc92749347ce0cd83631100087a263435dd3841a3cf2c91ed8f492f0e',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'rev-old')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-rev-old', '1941e767a77c39d4a4e6d6f665cdebc23dc512b1a9c2d15958a4b8adee034590',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'rev-old')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-rev-old', '35bfefffced9ec8d08ee00db0d48334a356c74cdbdac6f1d1b63d5d389b01790',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'rev-old')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-rev-old', '59b7e26eda79e06485bb2a402ea00a71e4490a56b0abe468364c82ad81569a26',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'rev-old')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth-rev-new', '0326c0164c4b473319b90537fb542bef11c23e2609c102662ab336b12e3f7776',
         run_boundary_cases('kept-tab-after-br-ideo-sixth', 'rev-new')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo-rev-new', 'f071ac0ca6eeb01660aeb15a1e7575f74013cecf3a031dbcb2e9db8a7081cce2',
         run_boundary_cases('kept-tab-after-br-sixth-ideo', 'rev-new')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth-rev-new', '9b6fc4bf286a20adbec620a48ae5413037d7df012430071d610b4351f793103c',
         run_boundary_cases('kept-tab-after-col-ideo-sixth', 'rev-new')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo-rev-new', '3d248f3f6107fcab60aa8e1203f087a837e7aad55c4bb8f1e6c09f7472f61810',
         run_boundary_cases('kept-tab-after-col-sixth-ideo', 'rev-new')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth-rev-new', '431c0ee3aa4ec2b2c683f70deb5955378de90a34a282192bbae074a4a603b372',
         run_boundary_cases('kept-tab-after-page-ideo-sixth', 'rev-new')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo-rev-new', '003b024c688d2e68bf7484f21fdb4774634e405920aa4685a4fa61399e7f0e10',
         run_boundary_cases('kept-tab-after-page-sixth-ideo', 'rev-new')),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-medium-math-ideo', '175840d7ac5d4165d48da1892907e2892f069b98ba4e6e29fe02c0b230c48a2d',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-medium-math-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-punctuation-ideo', '06aa18748b68367533162846e284d085e277efc0117b14201f32456cd5b684e8',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-punctuation-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-ideo', '8a8ea3ab4153e6fe49fff748a77040af278168fa0e6c3d0af13ac25bf9e3a496',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-sixth-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-medium-math-ideo', '971f07c6d1b878c657c7394a7bb870be32258633d233bf6979a97e6131295691',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-medium-math-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-punctuation-ideo', 'e2619b81dc0c7356f8636ff2ce2296c03230c764cbf1eee418d47a9eba8ebf32',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-punctuation-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-ideo', '652172e856909fecac9edeb0e77c89d81889b745e44b71c50f5b8110c4e2e9c2',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-sixth-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-medium-math', 'a044224e183bcc779f1784e02c5b95816930f816d3b18e3ac5439e11bcfa4f9e',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-medium-math'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-punctuation', '9bd8c3e091ca30f664c449d08a90ecdf9cddc7f9d49e888c4e389f9d45c1efe6',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-punctuation'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-sixth', 'd9645161c38435d8061c9f84a64edd804222992b64d63fe8c1a244a5d49247aa',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-sixth'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-medium-math-ideo', '01b6f4a34e4d6bcf09db3a8d026197606e8999256ea56b6dc340ade342eef027',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-medium-math-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-medium-math-only', 'bb70dce9e6e140e23a6172a6ce6f1e42bbd4175cad072b9f646e0526968f4bee',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-medium-math-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-punctuation-ideo', '659160de1d986fa645a504a4d4b2cda056055d17c0edec342fa94bc3e0628085',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-punctuation-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-punctuation-only', 'd4a8a2a1fb586e120942c16ac235fce1e62d3789069bae9d72b6d6a8a35e4915',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-punctuation-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-ideo', 'c89d58d878b2b39d5ed1974bde526b3fa7329c71a1e47ca0636dbcaaf2a3e591',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-sixth-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-sixth-only', 'b936b86d34a8d40cb49214f5da6cc8faf8bd9cfa2db9aa60f1d03cdcb54073b6',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-sixth-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-third-double', '2113afbf6fcd8d43cbac5a1dc6fa0637a8870db597b240ee379640f1cba17a25',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-third-double'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-medium-math', '133d9178294b6dbc4f55ad39cd765bee0e0377a66252a3909f0db9f1875e470c',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-ideo-medium-math'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-punctuation', '547e9b69535b61db0ec41116d4037cc91de0f120f48414ea16b7e4ef263734fc',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-ideo-punctuation'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-sixth', '85e6574fcd82c67e1d6ba47f6331d381403e506d332c34aec204718e62e59748',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-ideo-sixth'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-medium-math', '2b91b3744a125ce46acca20b6a224974149cc4ab7b21904041e6f31352c34a81',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-medium-math'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-punctuation', '015e4e1c74e0a4a1e59dcce384a8df3c392dfceb850a3104ee7dfcd44e496038',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-punctuation'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-sixth', 'fb482ad0ef7bbdcfec480e26ae92d360f4bac237243240dc791f38c9d316a838',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-sixth'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-medium-math-only', 'dff3e83d208ed815a39b06d41c628e605f7988aa4fa54e489414d9338e6d98eb',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-medium-math-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-punctuation-only', '0c2010700202552e7dc276b7606f5b17c7587ec19a95221985fff8a68a6ce1a1',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-punctuation-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-sixth-only', '36b302d3cf49e3af5910f7527af7e32c559496a01549a25ebabce1615b0867fb',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-sixth-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-medium-math-only', '6a115acd9bfd15250be0c0578231f47f226aefe8540062f8389cd23ce3175358',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-medium-math-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-punctuation-only', 'ef22b5a4ea7a2a699aef6fc3cbd285186af587c71c69c3ada033de59690f42a5',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-punctuation-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-sixth-only', '1e90a3cc72c0594be803c895810ba988e410a0a369b74ab61c7448518c4a9db6',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-sixth-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-third-double', '0966828739e3a16e7deb32bad51c04828ecfdaab2d93752e7925508ca8624358',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-third-double'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-emquad', 'ae7213b06fd72f6e0029ef1db16d1ec72bb40ebbc8df8aa75584c1e6c5a8de70',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-emquad'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-enquad', 'bd06629cba3a26f12091b102e6a06b996d46fb93d1d1d584c7099f8390cdc21d',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-enquad'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-quarter', 'df3e162ac2e0bf434427e26d2e5dc1739cd22aa643f0efb345b3c21a12aac677',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-quarter'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-quarter', '24b0d238d2662d32730490368a1f22adf723fb65bb9482aec6c7174f7c084665',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-quarter'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-hair', '609228bbecf483f4ae1bc57bfb4c79d541405887474afca0bac4da5b6fca2a0d',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-hair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-third', 'a948e245e1668d9f9e439c22439a593f032e1fa041cab5904e0d07a75baa03eb',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-third'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-quarter-ideo', '67ce23c1c2da490d1218ca13cfe336112bfeafb56da0c611cfaa8fa1cd54ac18',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-quarter-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-quarter-only', '52a56406e98405d13dcaea7ab888e776df1e02cc142425f43abdf9d734245a39',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-quarter-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-third-double', 'a03af8a05ab977806b90baaabad92c18048a3486ebcff30ba6f001b4a5ff7b43',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-third-double'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-quarter', 'cfdeba055d44d751be07a12800f10bb54e3b532b16201d8ec9d03187b3571082',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-ideo-quarter'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-hair', '39a3c2e5220f2434ae5c2c13db72426236522a323d8a20284db160a606e4b24b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-hair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-third', '884319c989663e15a9363cd901adf564796daaa82e8f227858e32abd334de390',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-third'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-quarter-ideo', '1e340ac996227ef78e204ef4da6cd608a9adfbccbaa2f75d7cc3114d688ddb7b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-quarter-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-quarter-only', '55f2588db9122388950d1c8eea530a0fefa590c76d58f863cd246b9880110f07',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-quarter-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-emquad', 'ea903ddde3a88f8ae09a53ea3675fdb65090d25141dd1b2276b8a8302636b33b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-emquad'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-enquad', 'adcaaac0994156e563a9682a9b0ce59443ff39455496e7aec5d16f7d1dc93c5c',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-enquad'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-emquad', '07263d7fc9f3050274dfcfd3efec1db3a20a3dd7d92183ffc344e7ee7a1f10a3',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-emquad'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-enquad', '73fed20a24c7087d40554bb8744ac5068591747498deffd0bb894d06c35a6f41',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-enquad'))),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-medium-math-para-end', '031ce66ddd467f13cd111cb686e79f983de94112dca56b6b202742de036427b1',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-ideo-medium-math-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-punctuation-para-end', 'ee72ca0c7330172e56e33a91783746aecb187b19e1dc15ed1284781e29c3e4bf',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-ideo-punctuation-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-sixth-para-end', '5b73cc6a31d8d85b2f754014ee56e9532449a4da1bdc9eaaa519e840efb81b3d',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-ideo-sixth-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-medium-math-ideo-para-end', '0c10f51bd4dfe861005b3e614b1d779f167cbb09408a10ca05c5526c378d034f',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-medium-math-ideo-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-medium-math-para-end', '5a07662d51231f53c353f9d2eb8ba5aecce3d8705c1dcd31d6bd87a58b750efd',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-medium-math-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-punctuation-ideo-para-end', '6ae04edd11ebcbe043b2ca2c6bf0ea8329658bdc48789bd745006607eaec4769',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-punctuation-ideo-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-punctuation-para-end', '6a3e67a31d73bf71fd253ab9024b48cce0435baf23ac7e3ef6b34b7f4d350196',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-punctuation-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-sixth-ideo-para-end', 'b7d3079a7066dc4c61175014a79a1fe37af98cfb76bc94a42c6be2a41b947711',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-sixth-ideo-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-sixth-para-end', '0fd0ac6d152914803a037ee7666ab737e263837d371c0b4ca7f062c6805b140c',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-sixth-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-third-double-para-end', '919a402ad31b93802821a8d42f1aad062cc581b8c1e9568790924316bee88235',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-third-double-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-double-para-end', '8c0658dd1c9348c46e32f078226b8d70346c4aba53178a3b377b4cade49a916f',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-ideo-double-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-narrow-para-end', 'ad2076286d8eeb8d41c44abf5ddea9130a285841a9f8d4a6f40745c0f2018b66',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-ideo-narrow-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-only-para-end', 'ac2138de662c5fbce51ad64ca5b4493e046e0f328f757dcf07a4f5fca012dbd3',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-ideo-only-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-quarter-para-end', '4ef8243205781770c509280381a530ac708a4c1dfd7f65f148e97d8dfa82901f',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-ideo-quarter-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-narrow-ideo-para-end', '14f0a8d567c2a9a3b7db9fd2dfc65793e96749dc2ddf35282fc323c4673d7d26',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-narrow-ideo-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-quarter-ideo-para-end', 'f50035ee054e23be36ba4a314e2cdddbcd6472578c6c96ac55ed24f9dc843f6b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-quarter-ideo-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-fig-ideo-para-end', '34346e47931ec3115e2e118d2b746e4b83d030e5afd7915d4e2917574093ca5d',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-fig-ideo-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-hair-ideo-para-end', 'f55c47c3f1b8783b2d657581a462a989f9885a96b1c57abb06427ad3aad18207',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-hair-ideo-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-fig-para-end', '3d208a5ff1c0d0f6dded8af65e0d4cd7fd20ba11a835f1df9e0ae64acd9cab2f',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-ideo-fig-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-hair-para-end', 'd744719d736ed3c7047425cb969aa95c804c8c2e728ab64e7df52f07359246ac',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-ideo-hair-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-ideo-nbsp-para-end', '1f705111d3ca0c578bcd8836a72a25e1e62699ba894a2bdd863ea572a3432621',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-ideo-nbsp-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-nbsp-ideo-para-end', '2c977c49238db0e11a040da3862a28c11d29e5cd59ee19d4f4bc5f7a1ca1561e',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-nbsp-ideo-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-quarter-para-end', '85df7d1fbf1d2e0f52329e5198f342d61828d33aeac287b70150f8f7adace63b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-quarter-para-end'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-hair-ideo', '11b911b4b22f51b97d4a6bb013524212a63fd771701d9ab159e5767572b99e7e',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-hair-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-hair-ideo', '1ad967ba6307836ad824daac91c03584d4662b33ce3182eb9f0ccbe7b8a3a757',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-hair-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-third-ideo', '2c76b2f6be961f706001dddbb8b2f6d7677dc9471b8605c2f57ca3fdc96ef58f',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-third-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-third-ideo', '614216e2ec531b8d21b2896f193c3dfb209c15d33c0365dbca9f31c60a18e35f',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-third-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-en-only', 'b3a75bbf67848d08041ccae4cce08a622363cbbd7716b972bab581889403e50d',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-en-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-em-only', '26ae0dcd26ab621a5cd659e7cb726a94159ed1c1a2ac28e88e130b52ec1a03da',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-em-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-en-only', '5e8c6fa93e71b934ff199bd8979bec000b61da1fa6c26a536bbedd2463b2c13b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-en-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-em-only', '8daf7dfd4df7afb7df56802650683f5235407652b7fde53c7a47295d9e878624',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-em-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-enquad', '2c180caa2572f728d768acd869513ebec107bd67f0f3dfc2cb404ad4c83aab32',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-enquad'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-emquad', 'ac56dd536599044c5f72101dfef667d01a7877fcede7b3e9ccfd4aeab06a28ee',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-emquad'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-third-only', '24055ba56d61f42368dc5019829e51898496d15ea0b6cf9c5c035f8599f68298',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-third-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-enquad', '30e2db32f8372a72d602ae67b5dbe8c5de15f3f4dd189c3d7a3835e3f04af803',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-enquad'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-emquad', 'a26b9b35492aeb14bc43a52264df81baf7f20a8a1cb55058698908a06224be88',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-emquad'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-nbsp-narrow', 'e9ef5fcbbef5307b65a31f65bbe1cda6dbfa4c56ded44b968b343188006583f3',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-nbsp-narrow'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-nbsp-narrow', '2e7b8d4dd56c64b878707e2bb5204ad1f01acbb4d6397cd4ca455e3d1b2a9ad6',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-nbsp-narrow'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-nbsp-narrow', '0776f238b4a8eca7b83c271b4dee6f9c06b8e2f6cbe0a35d1236e91a2f0059a8',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-ideo-nbsp-narrow'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-fig-ideo', '435132abc36d62c4cb645f69b8eadf15f382a4d0d31518bd4093202f38356859',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-fig-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-fig', '2432be67532e11ba7e9e1b940482f05b5dc2c9f2b19c9696b8804cccf9d28dde',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-ideo-fig'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-narrow-nbsp-ideo', '0753beeca33962a2c0b694b883d2386f8dc03c091d3a6d4c9fdda33d4bc9a29f',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-narrow-nbsp-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-narrow-nbsp-ideo', '4629b8bf0a86c81f0d639ae18c45038dc652cda918c700ca08686dfc55138ad0',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-narrow-nbsp-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-narrow-nbsp-ideo', 'f842cfdbd14bef6ec5c873e2feced6ca8e4b00b3dceafd08fd00ca98894ea5a3',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-narrow-nbsp-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-narrow-ideo-em', 'd829a2091de3cce5f43abef9adfcf7e5a3f42fd304cba5f7dff9225c6edcb110',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-narrow-ideo-em'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-narrow-ideo-em', 'bb3fad420a0c69e63ab1f38eb891af093f654949dd383bf702e0cb54ee56a203',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-narrow-ideo-em'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-em-narrow-ideo', 'aab2577c6a3ac06880a845c6b43499755adf1bc0b8d40bceba95130a1bb30727',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-em-narrow-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-em-narrow-ideo', '3d45408f34ddeab9c8b028c9b0d638724b0368d1494a111a05433f30bd025a7b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-em-narrow-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-fig-ideo-pair', 'c635314b01a187176fdc5f5724339d8331370544cf50b6e4aa433e39d3ca1f4d',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-fig-ideo-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-fig-ideo-pair', 'ea622cb6eb9c71cd9e76068ce0745d1bfeeda3d4657aa505301a56600dd03b77',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-fig-ideo-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-fig-ideo-pair', '7b66fe22c068bd4b064da3d47f0d0fe5875bd84a32a97d75fba055bd0a6482d0',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-fig-ideo-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-fig-pair', '82ce3e7ed0baa8ecc8830944199385ed04e0d729ea70d69af74ad224e6b1281c',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-fig-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-fig-pair', 'c7a660d5733745a8d3f975d3ec353ab30e8b035ff34d595c802ce9f4c033159e',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-fig-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-fig-pair', '0c2abd00c7d623f228791fe127ce48ef20bcfe5eb6fa12a5198e9bf1623d1050',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-ideo-fig-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-fig-ideo-em', 'a4720eebbd282a2483d3cda2cbbd7dc141f9a38dfd0b97796fb7e0e18457f159',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-fig-ideo-em'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-fig-ideo-em', '1ff7e418564eaa9309a647dd488483593c2587e29266af5aeaf3533ea6e1ae9a',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-fig-ideo-em'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-em-fig-ideo', '924b6fb51aa80bc294f0458a9af378aca21e658ecfba1c11de9dfe6daa51e390',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-em-fig-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-em-fig-ideo', '78a6ab423561427cba29a1b4d22680df968cd2d4ff021ef0228cfccb2b90b678',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-em-fig-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-fig-only', '069830a7f42d803906ce9ea3172af51220d1e3c5253a442668e3c695e8261622',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-fig-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-fig-only', '670322b7c08d1cb8223bc43105d40d9cbb566a0ed4e89b5cfafcee39d4c18b3e',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-fig-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-fig-em', '9e5910f058b00d44ff544cd8c9cec12f6af3522a870238016ec859596112d09a',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-fig-em'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-fig-em', '572548479f2dc0744733166c5679d60defb6169a4728560569074067ec587f69',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-fig-em'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-narrow-fig-pair', '9f13e03dac6ce55ef5071a52de57eeb1d8317cbbdc3ad34f5a4cc446ad29808a',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-narrow-fig-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-narrow-fig-pair', '9c9b64543a1f1029059cb3ee5e9d3faa9af57bbe566399469700844d30544ac2',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-narrow-fig-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-fig-narrow-pair', '9f4ce38c82882eeeb1fbce280009fe48641bf1d0df9301f5eb334fcee5158a16',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-fig-narrow-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-fig-narrow-pair', '9eacd16bedc0b92d8e7e8b82590d1ae40f79d714fb00d5d0e24b930c273e0081',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-fig-narrow-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-narrow-ideo-pair', '81223275b975358cf996de568f1b245eb2a0cea4df7169c8738bcb6bf6460de5',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-narrow-ideo-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-narrow-ideo-pair', '9a9954b511931b4f76a7f006dc2e155069ac4cf7023735f8c1ccd23b346a518a',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-narrow-ideo-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-narrow-ideo-pair', '4b58462e10d220f0540980ec29d8308b96bc7531d1722ec7c1ee8a36d3c995ed',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-narrow-ideo-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-fig', '3a5d4ab7599c42539f721d88920fc12ccca346eca941ae911c2e55837d65b126',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-fig'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-fig-ideo', '23d9f892eb0e9d1cee75001d7be3cb7c23f5dc14e8fea26e1ae8f2a39e5df5ac',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-fig-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-narrow-pair', 'e8abfc8f08fae493747182aad4e3863014b76a464c2e10b4691eddc1c14d0fc4',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-narrow-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-narrow-pair', 'b78075587cf5bb7c156cf527222f43b3b331955cb819ae32d4d3cd029a53f055',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-ideo-narrow-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-narrow-ideo', '115e4d1cb095365f3dce82cedb2c2ad441bf1cd2cd6b66cece17257dff7846fc',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-narrow-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-ideo-narrow', '4c2a34d2be9cc3f4e6a4527441e9989de67a7b3c5385de79ba1abe7a2d950b37',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-ideo-narrow'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-narrow', '7c47d99729bfd392ad62e2e8b5ed4c93dc5be14ccf23c07b4c396cdde2531791',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-narrow'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-narrow-ideo', 'b7178df2fdeb4d858c9dcac6914f08c7f214982b4e2c4eea2ae05d099c3699bc',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-narrow-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-narrow-only', '178cb1283b09367d1f90473a5f4c2ebe20a085d781fca28117af651b69254483',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-narrow-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-narrow-only', '69182a781bef3921280095a7c166a08174edc0dadcba52c53cfae25d4001412a',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-narrow-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-narrow-ideo', '111003fdf1f7e680a880e9e6727447a4273d259c2e365fff3f61345df7210f2b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-narrow-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-narrow', '7b469ebd8af0a7c2d68648f661e7187036d7117e6ee8dd1d5286d02dc2896ce5',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-narrow'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-narrow-pair', 'ada940c2c70e0618ddbe97fd7a292b738752c71d313ab2b673cb528687592601',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-narrow-pair'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-nbsp', 'e6557af2e220abcf8d92efebcb06385b3998fcc4cd3712ccfc2e6b2b292a9844',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-nbsp'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-ideo-nbsp', '2f80a50c54ec405c8e284a777e2521040b1be40a9811c3a1893fc36b578e45ec',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-ideo-nbsp'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-nbsp-ideo', 'd10f7943352fe6c366f269785cb225ecae74c47318e2133e6863c85eb5c9aeed',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-nbsp-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-narrow-only', '9fed715fe357f5ef9afe6071a8b9e44b56aaabb79fa0d547f3ad270e0fd5190a',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-narrow-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-fig-only', '3858286858b9a5cd3ce7e7bed49380ff741e5367fde8ac79fa7412843e84dbff',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-fig-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-nbsp-ideo', '6e0f969fd81723732444d2fb975d4815de0aea8f0d7476dd6c8bd73d6d4d4d91',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-nbsp-ideo'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-wide-blanks', '673433b0363cb4aebe06326f8f228c0a385adb3ae6985898966ab0dc7f585634',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-wide-blanks'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ideo-only', '6f9e9c4fa40abe96a37546b9cdc45dfcb755dd5ac0295bb42c0c6cee98e6e703',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ideo-only'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-wide-fig', '096e84577de6c22d68f10795efa5485fec0677e53a8291a2cb2e3a4ee048fa6b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-wide-fig'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-fig-wide', '78c14ce7972eaf23fcf200da35ebfee8501a7f14caeb6f6797c61460cb7c3e00',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-fig-wide'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-nbsp-thin', '87becabca7d74b67841476a54f0ded65cc5542cf30a13d7794e1477db4865e59',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-nbsp-thin'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-nbsp', '6bc4b67bd46a43f41c1f4e3aaa03e306ba9942e2924828a5239ab269bca317d7',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-nbsp'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-wide-blanks', '10a125ea6a2ee26e99eea99d737cd510ecdeb9a7e961aeb432d3bcb57575fb5f',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-wide-blanks'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-nbsp-empty', 'e0b133b9cf9636155d906627a301e8aa2163b3e881a630c91c07cdabac787a19',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-nbsp-empty'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-mixed', 'd804210067da5f1e1285f222990032ed3c98d3a861a4cc5c71e2915545ce78d8',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-mixed'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-nbsp', '73bd4352be24f55de1bf4b4b1337e2ac03b3136275ec0b87f2c9bb227a973249',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-nbsp'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-fig', '43c750ec5fa9e60800dffeca71c131e8a81c2d7842d10e0faa9163674fe00276',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-fig'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-nbsp', 'ec59021db8d692a18bde42f6d3801c6f37555a3b4b8f2cd58591b52b56f4fed7',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-nbsp'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-fig', '9ff548310b0d168ca09626481e0478a6ae95f81112deb6cd5cd04acf57ca8c75',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-fig'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-wide', 'f5d5662e4e5496bfdcc0013a9b394b86490d60a809ad2aaebd838f3942091c9b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-wide'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-ascii', '2a3850a3ac5facfbe4966ebfc4286c1b8f4760da6003f764314435390eb8906d',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-ascii'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-space', '0916f13600d9c5c321a283c01720b44844e48cfc67bb0dc5f1305de3ed091a6a',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-space'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-empty', '7b8e35445ef36945967c5e7f1d17b27c27a2669a7fc2c440e8a0a13d760ff1e1',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-empty'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-empty', '2be726c829a23a7f2ee426f5df26b87202e49aad189cd42f278fa42ebaf3c38c',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-empty'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-empty', '92bd6230c4461aae773d5da305c70a319018fe71c732151d7a3248eef0354ee0',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-empty'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-no-tab', '14971f20f4bf42d0ee0a72f073ecb1aabb766234a2b3fdd2bcaec4941a5a376e',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-no-tab'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-no-tab', '141ec60f5205af523343ebd17cf5d4ae03a70a4b07d8934caa06f81964f06061',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-no-tab'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-no-tab', '836a048d36c86170ad18a47b104ca4dbe783412e47edff1e575f3da90e75d6c1',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-no-tab'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-wide-text', '3915a9a595d2fb7e21a28cafd6e2dce7ee76e4a6b1a2b31511310249b104f296',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-wide-text'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-default', 'e542508abbc8e48a81b38b5b6b253182c4320d40379f64fb7206d38c27f54a7f',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-default'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-page-center', '25f16429517aa6b7495681e6f5150da883da6ac3fc910b90cefcd14416f7b823',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-page-center'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-default', '677e3a06361e67c7efdb694c8fdf8482ef14ee2caf4ee0ab18e627aee82afb18',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-default'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-behind', '9fe2b317089795a9bfcb7a4bd2bf550a2277732b8a7909a690ac14b59f4fc841',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-behind'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-default', 'e5cc9ea714a3482d246f34935ba66fff4e6b2a17851d380737b226929e3f6790',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-default'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-behind', '4803ea0e9706c9a69baa78f7f0531297dc8ca3f9d71c6776dc1932a8d27522f3',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-behind'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-left-near', 'fcd6886428fcff884c975d8f29079ed03cbab590774e5852115f6e9d5e8b4ed0',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-left-near'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-left-center', 'e84b38c2aadef5c512d9d6b52db91ee2c8824ce28c193a6abad3a297f9b46393',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-left-center'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-right', 'eb470f1f6f6b045087cbd0ea56af6235e5e111250d32a3ab3d72ffe3cea217cf',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-right'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-decimal', '47eac2099ed38e025b862fde7aef377a988b258a6f6872297d38e079934f8c39',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-decimal'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-left-near', '4f1d5166f5bc3569ef4b7fdcbd2a81ec378aab23c0dbc075335be3d8a767c6c7',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-left-near'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-left-center', 'f14cb653c49c9b5610a604c2f7b62f5c88b7c0065f4d4ac63c42cf9669c36f52',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-left-center'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-right', '33d2db5b85f2087bdf84d830c11a95c802862c9e2009a58be0f5fae98a3d1054',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-right'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-decimal', '4fd6b6d5c66a0faa692cd3888a756543cde2c13103cd1d90635354708f857373',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-decimal'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-center', 'fb952026e4b64fcba5f00ba64cbd3f6cb1e2a4fa4f8b2567fb916d2c5a9f8c79',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-center'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br-center-left', 'f1159398781624f94faec2d8a97abd5fe416e824d04e21e13b08e38e3453e3dd',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br-center-left'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-center', '499abd30d676e8b1e2a1cc04ce269df96ccc66096427cc6cdc02aca960fd903f',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-center'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col-center-left', '1937b8c44853c090d227127ba4ddaeaa625de6309f2f08a14f80f32dac1be482',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col-center-left'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-br', 'b4d8f179169140eb820dd247df798476e1bf9c4240491bbc6bd6654cbe4c4c31',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-br'))),
        ('proportional-picture-border-mix-ptab-kept-tab-after-col', 'ed57e453642031fa4d3eac43ffc82ac4e1e94c4b7e51248bbb21b2b49d450d89',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-after-col'))),
        ('proportional-picture-border-mix-ptab-kept-tab-two-left', '745e516549d03dbda2513adcd4bba87a14c10455d2a0a93d20e8723a218bdafb',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-two-left'))),
        ('proportional-picture-border-mix-ptab-kept-tab-two-center', '5c10aae15ca6fa9d606c8d925b9b892b07cf38fada812eec267a4b14abbabf27',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-two-center'))),
        ('proportional-picture-border-mix-ptab-kept-tab-center-before', '300e66ee0bdceba4ff883eecdb53be95c11d32e106ba16fce6aec72f85179b22',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-center-before'))),
        ('proportional-picture-border-mix-ptab-kept-tab-right-edge', '5065cdbbd7fcad1e753f887fd43a5cda5c407cf14eee8faa90944181e796ee56',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-right-edge'))),
        ('proportional-picture-border-mix-ptab-kept-tab-dec-out', '80bee051bd0637802268add7644dfae213dcb9ef48b5c7d2097d4704e0b0ab32',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-dec-out'))),
        ('proportional-picture-border-mix-ptab-kept-tab-cont-text', '36b49a8c50dd342a28a66e21f764d52580710e9cc4849fc136d98df75b248399',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-cont-text'))),
        ('proportional-picture-border-mix-ptab-kept-tab-edge-heights', 'a9dabe596ba0163e61f4bd82bb014e79794af2606a0cc0ed3d001a4a8b12c4e4',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-edge-heights'))),
        ('proportional-picture-border-mix-ptab-kept-tab-pos-edge', '477f70b0eb240a1ec6d9ef09e4abdde4ab34ff496f5bfd37ed97484112ecdf41',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-pos-edge'))),
        ('proportional-picture-border-mix-ptab-kept-tab-pos-far', 'd880909de0aa9a4ec1e00c4335fa9987c818de9e7f2597cfc064a1afa22740a4',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-pos-far'))),
        ('proportional-picture-border-mix-ptab-kept-tab-pos-in', '72b56e011c8c947697c17015861f6c67ec7b3e75e0ecbedba307fe6cb8064a19',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-pos-in'))),
        ('proportional-picture-border-mix-ptab-kept-tab-pos-out', '37389d82610c74e1d7ccbc39833d4dba0700a768db186f65da699d237b6b4113',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-pos-out'))),
        ('proportional-picture-border-mix-ptab-kept-tab-pos-near', '49bcd87f8b2bc4a589d9e71075de93b859803b4b53e681fde90d31a931c8a9bc',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-pos-near'))),
        ('proportional-picture-border-mix-ptab-kept-tab-nbsp', 'fdf70bbaa5a31f1b3fa55237b202befee8677a25c8d3f872f85148c9b1dfe950',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-nbsp'))),
        ('proportional-picture-border-mix-ptab-kept-tab-shy-blanks', '2b556c766d23fca48b3659a709a1964713744e62497bfc9b802671d5fa1f1176',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-shy-blanks'))),
        ('proportional-picture-border-mix-ptab-kept-tab-fig-blanks', '18e0ecfe482f0a043b1bca106ebede61bb581e7599ccbdb1f785c254cc963467',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-fig-blanks'))),
        ('proportional-picture-border-mix-ptab-kept-tab-med-blanks', '34882359d005c743e7299b2873551292cf3bc1bb0b115a5d89377a1362eecb95',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-med-blanks'))),
        ('proportional-picture-border-mix-ptab-kept-hair-end', 'bd526341ebb550bf09e01e45ef76bea4f78328923235d824d23a0cc56b1f637b',
         (case for case, *_ in picture_position_tab_ending_variants('kept-hair-end'))),
        ('proportional-picture-border-mix-ptab-kept-narrow-nbsp', '0ce1e530c73a21fd14a2be4b18f25eced3fc2084cf98295c87565b0de269c971',
         (case for case, *_ in picture_position_tab_ending_variants('kept-narrow-nbsp'))),
        ('proportional-picture-border-mix-ptab-kept-next-words', 'f93f551106305d16dce4e13ecdc5002106e1acdc2ebcafb931bc80ff3c07c2b5',
         (case for case, *_ in picture_position_tab_ending_variants('kept-next-words'))),
        ('proportional-picture-border-mix-ptab-kept-tab-wide-end', '41cc6737df3b7d85c8530b25086b9fb30661d8a0abddfbf4ccfcac06d9da57f3',
         (case for case, *_ in picture_position_tab_ending_variants('kept-tab-wide-end'))),
        ('proportional-picture-border-mix-ptab-kept-room-right-end-space', '74932f0e1448d6791a403cbc448c7ca904de5aec155b6a5b7b4d07c40509c5df',
         (case for case, *_ in picture_position_tab_ending_variants('kept-room-right-end-space'))),
        ('proportional-picture-border-mix-ptab-kept-room-right-end-nbsp', '79da9898972ec0089292c342ed57a7b18c45d21356ba2eee762648ff1e80f6d9',
         (case for case, *_ in picture_position_tab_ending_variants('kept-room-right-end-nbsp'))),
        ('proportional-picture-border-mix-ptab-kept-room-right-tab-left-out', 'fba19633ef832778225dbc28a91db02dbed9427e33cd61dcd0f7915abc84bcb5',
         (case for case, *_ in picture_position_tab_ending_variants('kept-room-right-tab-left-out'))),
        ('proportional-picture-border-mix-ptab-kept-room-right-tab-right-out', '90942a0c407395b2fa9b2b95544d84b0be7b297a0b1329d0d22d6d2f481c348d',
         (case for case, *_ in picture_position_tab_ending_variants('kept-room-right-tab-right-out'))),
        ('proportional-picture-border-mix-ptab-kept-room-right-signed', '51d643e0f687d2b7a2fe186a1dca6802f72ca60360c91a099b65d0309fcf3929',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-room-right-signed'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-hang-wide-mid', 'a23a2405706904314cd3276ad7369ab42e948962fedeb7df0fdff1585155b034',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-hang-wide-mid'))),
        ('proportional-picture-border-mix-ptab-kept-room-right-hang-margin', '561c75bac7ecdb25f7359eb9e4d528d39ee5b5ae3080245d0a0d1635a52ae2ff',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-room-right-hang-margin'))),
        ('proportional-picture-border-mix-ptab-kept-room-right-hang-indent', '2f12e2fcf331b619fc5694e310632c151cb50bbf08cf6d844c68c381e1a99865',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-room-right-hang-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-hang-tight-mid', '8a38dfba9d676f3bd37aa78e36c7bb7e20afa0d18adcea01e007d593735fd59b',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-hang-tight-mid'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-hang-tight-first', '982bf859b5251fdf8a5312c258fa8975cfa431c4dc3a720d857692fbcf27e56f',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-hang-tight-first'))),
        ('proportional-picture-border-mix-ptab-loose-line-right-hang', '343f26d003fa6f9c039987c2d013d8b6830ca45998d9de693d28b8d768394121',
         (case for case, *_ in picture_position_tab_flow_control_variants('loose-line-right-hang'))),
        ('proportional-picture-border-mix-ptab-loose-flow-right-hang', 'd6e462fbd0a99ff6ff958a7ed11d65fa05bc021829aadd1f2fc9b01f58d439a0',
         (case for case, *_ in picture_position_tab_flow_control_variants('loose-flow-right-hang'))),
        ('proportional-picture-border-mix-ptab-kept-flow-center-hang', '0f266cea8189c495deea5caf30b5fc0a6e7093bc4fa574083b05ecccc2968442',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-center-hang'))),
        ('proportional-picture-border-mix-ptab-kept-flow-left-hang', '36e5291d3084b5e79abc25316f419d615b91910a3d4cb3ceed86d7528b5e65f4',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-left-hang'))),
        ('proportional-picture-border-mix-ptab-kept-line-right-hang-margin', 'fc801a6f89529ba7d12bcab45fc989f079bb842385292622a76be184367f42b6',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-line-right-hang-margin'))),
        ('proportional-picture-border-mix-ptab-kept-line-right-hang-indent', '8630e0b25cef58e8c1fb87cc215ba72988444ff34b3534d555e37e4f2f4b28e0',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-line-right-hang-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-margin-mixed-lines', '585f4ea77c772c26751afb1f3da44f2ffdb225408135d92d999bc3d2e6c6fdd4',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-margin-mixed-lines'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-indent-mixed-lines', 'a1fc212bef27577dcfb5ab6787d9232b9e654bab1e8bd95f8d6b8af6dbac52d1',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-indent-mixed-lines'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-margin-cross-indent', '6467fde4f8578a05961df6a6b02f066d4ed222dd271ea5844f362c2d332a4440',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-margin-cross-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-indent-cross-indent', 'cf9e7d41b5f6c3afb5b27af858a9b6a39fb50481ebc48b904487051a85f7f422',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-indent-cross-indent'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-margin-hang-depth', 'c9db13f28560d7ad7b477f2aaec04a30fd48eda3ed06defb01a27d6eb7213682',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-margin-hang-depth'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-margin-first-line', '417b11d25d8c8febc519ee7db58882b2e6770625c357aa13ca3af9f3ac48e745',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-margin-first-line'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-indent-first-line', 'c3c2a4103dcd25e89e3eb3dd5f1644e4c4faa29639ef3a8284f21161297409d2',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-indent-first-line'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-margin-signed', '1533fd8ab6b0fecdad07f4fab2f914693eb97f0564a63e1704eec88994fa192b',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-margin-signed'))),
        ('proportional-picture-border-mix-ptab-kept-flow-right-indent-signed', 'f8d9c482095071c430c660fa40c0741a2cf03ac82520bcca4981cf0b7bafd0d1',
         (case for case, *_ in picture_position_tab_flow_control_variants('kept-flow-right-indent-signed'))),
    )
    print_layout_groups = {group for group, _, _ in print_layout_captures}
    captures += print_layout_captures
    registered_groups = {group for group, _, _ in captures}
    missing = PICTURE_TAB_REGRESSION_GROUPS - registered_groups
    require(not missing, f'Unregistered picture tab regression groups: {sorted(missing)}')
    for group, digest, cases in captures:
        is_picture_tab = group in PICTURE_TAB_REGRESSION_GROUPS
        if picture_tab_mode == 'only' and not is_picture_tab:
            continue
        if picture_tab_mode == 'skip' and is_picture_tab:
            continue
        if group in print_layout_groups:
            check_capture(
                CAPTURE_ROOT / group / f'word-{WORD_VERSION}-print-layout.zip',
                digest, {name for name, *_ in cases}, output_dir, native_executable,
                True, ('--without-page-image',), independent_print_layout=True, print_layout_only=True,
            )
        else:
            check_capture(
                CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
                digest, {name for name, *_ in cases}, output_dir, native_executable,
                system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                independent_print_layout=True, compare_vector_shapes=compare_bordered_picture_bounds,
            )

    if picture_tab_mode == 'only':
        return

    check_capture(
        CAPTURE_ROOT / 'proportional-picture-border-mix-plain-keep-next' / f'word-{WORD_VERSION}.zip',
        '5cfc526e434bce8331026b1266d45543902e9d81f3ae2a472d576a8493c75561',
        {case[0] for case, *_ in fixed_bordered_text_column_break_variants()}, output_dir, native_executable,
        system_fonts, ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_bordered_paragraph_rules,
    )


def compare_bordered_picture_bounds(word_pdf, native_pdf, fixture):
    compare_facing_picture_bounds(
        word_pdf, native_pdf, fixture, raster_grid=True, pictures_per_page=None,
        total_pictures=2, allow_transparent_padding=True, grid_edge_tolerance=.06,
    )
    compare_bordered_paragraph_rules(word_pdf, native_pdf, fixture)


def compare_bordered_paragraph_rules(word_pdf, native_pdf, fixture):
    from compare_windows_borders import compare as compare_border_geometry
    from generate_windows_bordered_proportional_picture_cases import BORDER_INK

    pages = compare_border_geometry(
        word_pdf, native_pdf, ink=tuple(channel / 255 for channel in bytes.fromhex(BORDER_INK)),
        allow_raster=True,
    )
    require(any(page['word_rectangles'] for page in pages), f'{fixture}: Word PDF has no border ink')
    unmatched = [page for page in pages if page['word_uncovered_count'] or page['native_uncovered_count']]
    require(not unmatched, f'{fixture}: unmatched paragraph rules: {unmatched}')


def check_mixed_line_alignment(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_line_alignment_cases import mixed_line_alignment_variants

    check_continuous_text_break_capture(
        'mixed-line-alignment', 'ff2d0f1a25b51d66e1f01de5ea532fa0a11b3a95cfd21a4ae922dcc128cb5036',
        mixed_line_alignment_variants(), output_dir, native_executable, system_fonts,
        total_pictures=0,
    )


def check_flexible_line_alignment(output_dir, native_executable, system_fonts):
    from generate_windows_flexible_line_alignment_cases import (
        flexible_picture_font_variants, flexible_picture_variants, flexible_text_variants,
        short_picture_baseline_variants,
    )

    for group, digest, cases, pictures in (
        ('flexible-picture-baseline', 'f84e274f22aa9e73f69979fdd57abf7033c4b318f49eb645398aee1d5a1064dc',
         (case for case in flexible_picture_variants() if case[3] == 'baseline'), 2),
        ('flexible-picture-explicit-alignment', '6208c45ed4327b0af12c41925ff99ad628501c314dec94ae4abea67ae6a6f021',
         (case for case in flexible_picture_variants() if case[3] != 'baseline'), 2),
        ('flexible-picture-only-baselines', '7070aa6326abfff9bc1c7df54bdcc14d0fcbeff141ea7f7245db0e0c7b3e8f57',
         short_picture_baseline_variants(), 2),
        ('flexible-picture-font-controls', 'b4101b14cf69ba55f1b0e0e5f6f00a6a9a9173dec9803492609b1be5995c0ae0',
         flexible_picture_font_variants(), 2),
        ('flexible-text-controls', 'f026f8e2fb489294f90dc22a4cc698758ca00e805e0d94243bf3dee793da8c79',
         (case for case in flexible_text_variants() if case[3] != 'bottom'), 0),
        ('flexible-text-bottom', '7098960c6c70cfe5eae413aedf45cceace437614793825eb97bec2dd77318a68',
         (case for case in flexible_text_variants() if case[3] == 'bottom'), 0),
    ):
        check_continuous_text_break_capture(
            group, digest, cases, output_dir, native_executable, system_fonts,
            total_pictures=pictures,
        )


def check_flexible_picture_page_fit(output_dir, native_executable, system_fonts):
    from generate_windows_flexible_line_alignment_cases import flexible_picture_page_fit_variants

    check_continuous_text_break_capture(
        'flexible-picture-page-fit', '908d23ffea11cb52bbd7bacf4de42fa6ed1765b772f77d865b32d5c16f3efd88',
        flexible_picture_page_fit_variants(), output_dir, native_executable, system_fonts,
        total_pictures=2,
    )


def check_mixed_drawing_overlaps(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_drawing_overlap_cases import (
        mixed_overlap_collision_variants, mixed_overlap_control_variants, overlap_page_edge_variants,
    )

    for group, variants, digest in (
        ('mixed-drawing-overlap-controls', mixed_overlap_control_variants,
         '837984fb5d8c5748c2c203c1f44459c27501cd5d81a756c60d68278c7a4c614c'),
        ('mixed-drawing-static-collisions', mixed_overlap_collision_variants,
         'd7680afb9a6060c7d87d9b4030688d88cb4911a431c7ecada45b8c67fd7291cc'),
        ('drawing-overlap-edges', overlap_page_edge_variants,
         '12991cf1b06cb3268cb5f97db35ebd15788493b03c742f98d067a21302f350e5'),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants()}, output_dir, native_executable,
            system_fonts, ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
        )
def check_square_drawing_collisions(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_drawing_overlap_cases import square_drawing_collision_variants

    check_capture(
        CAPTURE_ROOT / 'mixed-drawing-square-collision-suite' / f'word-{WORD_VERSION}.zip',
        '69399efa3a57b3c41730d435b32cc65b606e8b6b0808fc8165a595ea52a7114b',
        {name for name, *_ in square_drawing_collision_variants()}, output_dir, native_executable,
        system_fonts, ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_rotated_mixed_drawing_collisions(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_drawing_overlap_cases import rotated_mixed_collision_variants

    check_capture(
        CAPTURE_ROOT / 'rotated-mixed-collision' / f'word-{WORD_VERSION}.zip',
        '9f67c56958f7c1b50ec563031867842fd2e2d5574f9203083f4d42dd45fc9e90',
        {name for name, *_ in rotated_mixed_collision_variants()}, output_dir, native_executable,
        system_fonts, ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_mixed_line_anchors(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_line_cases import (
        mixed_line_alignment_variants, mixed_line_collision_variants, mixed_line_control_variants,
    )

    for group, variants, digest in (
        ('mixed-line-anchor-controls', mixed_line_control_variants,
         '12e030ceb25b83863a25165078e1a9da1b6d31841e571b008f08bbeb3b06c6c6'),
        ('mixed-line-anchor-collisions', mixed_line_collision_variants,
         'a95f25f0a358c24a24522a0f168b8dda06429619f2971fb5252b154dec278a81'),
        ('mixed-line-anchor-alignment', mixed_line_alignment_variants,
         '95f4dd64874f81b39036da2c943f190865dc7560aed50f8effdb9b7193260ee0'),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants()}, output_dir, native_executable,
            system_fonts, ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
        )

def check_line_alignment_boundaries(output_dir, native_executable, system_fonts):
    from functools import partial
    from generate_windows_mixed_line_cases import (
        omitted_line_compatibility_variants, shape_line_pitch_variants, single_picture_alignment_variants,
        small_floating_shape_variants,
    )

    for group, variants, digest, compare_bounds in (
        ('shape-line-alignment-pitches', shape_line_pitch_variants,
         '3720c44072e6aa29c255c10d256daad8b435cbf90cfc93499ae4e80b23f6e9f3',
         compare_mixed_drawing_bounds),
        ('single-picture-line-alignment', single_picture_alignment_variants,
         'dcac4aeddc5addab0f39042b1e161c3032dce8af26324049a460a79b92f8edf7',
         partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True,
                 allow_transparent_padding=True, grid_edge_tolerance=.06)),
        ('line-align-unspecified-compatibility', omitted_line_compatibility_variants,
         '1b3df2081fed7b31b90b970cdb70d71cf3296c092ac40ab964a2e513a05010af',
         compare_mixed_drawing_bounds),
        ('small-floating-shapes', small_floating_shape_variants,
         '2bb291fdccbb24e9c1a63177695f2f294b8eb06ca8918bb021579c3eeb341b1b',
         compare_mixed_drawing_bounds),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants()}, output_dir, native_executable, system_fonts,
            ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True, compare_vector_shapes=compare_bounds,
        )


def check_natural_drawing_collisions(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_line_cases import natural_spacing_variants, short_shape_collision_variants

    check_capture(
        CAPTURE_ROOT / 'natural-drawing-collisions' / f'word-{WORD_VERSION}.zip',
        'a1ab1b42ed79bdeab7f048682e5a7ca96971f863fab76c752c689018e2aa1be1',
        {name for variants in (natural_spacing_variants, short_shape_collision_variants)
         for name, *_ in variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_auto_terminal_mark_lines(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_line_cases import auto_terminal_mark_variants

    def compare_bounds(word_pdf, native_pdf, name):
        if name.endswith('-objects1'):
            compare_mixed_drawing_bounds(word_pdf, native_pdf, name)

    check_capture(
        CAPTURE_ROOT / 'auto-terminal-mark-lines' / f'word-{WORD_VERSION}.zip',
        '374a9665032993f9d0793bda5d6bbeac4139b32f69f53f9d87ccb252747a810a',
        {name for name, *_ in auto_terminal_mark_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_bounds,
    )


def check_manual_empty_bands(output_dir, native_executable, system_fonts):
    from generate_windows_manual_empty_band_cases import empty_band_variants

    def compare_bounds(word_pdf, native_pdf, name):
        if '-pair-' in name:
            compare_mixed_drawing_bounds(word_pdf, native_pdf, name)

    check_capture(
        CAPTURE_ROOT / 'manual-empty-bands' / f'word-{WORD_VERSION}.zip',
        'fe0e2e60b6bc1c89501514f2b6c85454865fcc83e68d2853c28ae8f0f74c5ab8',
        {name for name, *_ in empty_band_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_bounds,
    )


def check_single_line_shapes(output_dir, native_executable, system_fonts):
    from generate_windows_manual_empty_band_cases import single_line_shape_variants

    check_capture(
        CAPTURE_ROOT / 'single-line-shapes' / f'word-{WORD_VERSION}.zip',
        '91795bb2ca1431651ed13da2a85dd1488ad48b5bac6dc06f73f7a23a71ce2d70',
        {name for name, *_ in single_line_shape_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=compare_wrapping_shape_bounds,
    )


def check_lookahead_auto_lines(output_dir, native_executable, system_fonts):
    from generate_windows_manual_empty_band_cases import lookahead_auto_line_variants

    check_capture(
        CAPTURE_ROOT / 'single-shape-auto-lookahead' / f'word-{WORD_VERSION}.zip',
        'a8c7b6098f7dd847b3421de0703e402fe65f1a012a82785eee9a27201be01008',
        {name for name, *_ in lookahead_auto_line_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=compare_wrapping_shape_bounds,
    )


def check_single_shape_offsets(output_dir, native_executable, system_fonts):
    from generate_windows_manual_empty_band_cases import single_line_shape_offset_variants

    check_capture(
        CAPTURE_ROOT / 'single-shape-offsets' / f'word-{WORD_VERSION}.zip',
        'fda2182df478f67da36296bf821e1c28170d7f4ed4bc47c104f885ba203cc465',
        {name for name, *_ in single_line_shape_offset_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_wrapping_shape_bounds,
    )


def check_line_shape_controls(output_dir, native_executable, system_fonts):
    from generate_windows_line_shape_wrap_cases import empty_line_shape_variants, top_bottom_line_shape_variants

    for group, variants, digest in (
        ('line-shape-wrap-controls', top_bottom_line_shape_variants('none'),
         'b5bfd7d744953b267b88f5c429fd8ce3858ff5a053341dd6247929fcf645e6fd'),
        ('empty-line-shapes', empty_line_shape_variants(),
         '5981534aad21b5ca40a20722e26be24e10b0765b31580adbdc7e4e8f4561df1d'),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants}, output_dir, native_executable, system_fonts,
            ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True, compare_vector_shapes=compare_wrapping_shape_bounds,
        )


def check_line_shape_top_bottom(output_dir, native_executable, system_fonts):
    from generate_windows_line_shape_wrap_cases import top_bottom_line_shape_variants

    check_capture(
        CAPTURE_ROOT / 'line-shape-top-bottom' / f'word-{WORD_VERSION}.zip',
        'd87bd3a67cca4b656ac5b430af9654823749d2c25023371be88ad05d66d709a2',
        {name for name, *_ in top_bottom_line_shape_variants('top-bottom')},
        output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_wrapping_shape_bounds,
    )


def check_line_top_bottom_offsets(output_dir, native_executable, system_fonts):
    from generate_windows_line_shape_wrap_cases import vertical_wrap_offset_variants

    check_capture(
        CAPTURE_ROOT / 'line-top-bottom-offsets' / f'word-{WORD_VERSION}.zip',
        '97c8a33eb503fcdc00d14a7940855cb44fac42813cc7d5bed0d370175aa20b02',
        {name for name, *_ in vertical_wrap_offset_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_wrapping_shape_bounds,
    )


def check_mixed_vertical_wrap_controls(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_vertical_wrap_cases import mixed_vertical_wrap_control_variants

    check_capture(
        CAPTURE_ROOT / 'mixed-vertical-wrap-controls' / f'word-{WORD_VERSION}.zip',
        '03f5d69aa2d047cbc2a2b88e4aa1cf29db0f4bde9f3b3c73c78a5f32c46567d7',
        {name for name, *_ in mixed_vertical_wrap_control_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_mixed_vertical_wrap(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_vertical_wrap_cases import mixed_vertical_wrap_variants

    check_capture(
        CAPTURE_ROOT / 'mixed-vertical-wrap' / f'word-{WORD_VERSION}.zip',
        'd7c294255f9853a4f7f51273e4a7013ef5b990f3ac5ad4859fdae9555376184c',
        {name for name, *_ in mixed_vertical_wrap_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_short_mixed_vertical_wrap(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_vertical_wrap_cases import short_mixed_wrap_variants

    check_capture(
        CAPTURE_ROOT / 'short-mixed-vertical-wrap' / f'word-{WORD_VERSION}.zip',
        'c79c9af6f3a1dbb4d5e710c2bfe527bc420fa4bc8fa9a1aafd3443f7fc1a2637',
        {name for name, *_ in short_mixed_wrap_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_picture_first_square_controls(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_vertical_wrap_cases import picture_first_square_controls

    check_capture(
        CAPTURE_ROOT / 'picture-first-square-controls' / f'word-{WORD_VERSION}.zip',
        'bd666836904ca61add35cb07f8f20e03ec6e0821f450545283907c7e0190e0a1',
        {name for name, *_ in picture_first_square_controls('same')}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_picture_first_square_lookahead(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_vertical_wrap_cases import (
        picture_first_square_controls, picture_first_square_offset_variants,
    )

    for group, digest, variants in (
        ('picture-first-square-lookahead', '86f22116c0de4e676a219734c89834c2fe2ff39d1eb6f2cf149b51f82a64fb20',
         picture_first_square_controls('split')),
        ('picture-first-square-offsets', '5ad5d042bb88203498550d93ff7dec7dbacaffb83e07421d9cef3a07a3fd277d',
         picture_first_square_offset_variants()),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants}, output_dir, native_executable, system_fonts,
            ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
        )


def check_line_square_overlap_flags(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_vertical_wrap_cases import (
        picture_first_square_overlap_variants, square_overlap_order_variants,
    )

    for group, digest, variants in (
        ('picture-first-square-overlap-flags', 'e17ec7e7cebbc8b2bf449e7e711b47a29c13f186aee2bc97adaf9eee79d4cd4b',
         picture_first_square_overlap_variants()),
        ('line-overlap-order-picture', '0102743c9372b5af6ef12e99f24a87a62e0501940ddd7046fbf6ee4e1bf85e3a',
         square_overlap_order_variants('picture')),
        ('line-overlap-order-shape', '4f1e0f0770085e93df1db9a998228e2f97c6d6fc579333a9606bb732fbda7c0c',
         square_overlap_order_variants('shape')),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants}, output_dir, native_executable, system_fonts,
            ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
        )


def check_picture_first_vertical_wrap(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_vertical_wrap_cases import picture_first_vertical_variants

    check_capture(
        CAPTURE_ROOT / 'picture-first-vertical-wrap' / f'word-{WORD_VERSION}.zip',
        '17d126991c9c7db84274d18733b9564289b9de23521847e65be01998c39a92e0',
        {name for name, *_ in picture_first_vertical_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_mixed_wrap_overlap_references(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_wrap_overlap_cases import (
        mixed_square_overlap_reference_variants, page_fixed_contour_overlap_variants,
        page_fixed_mixed_wrap_variants,
    )

    for group, digest, variants in (
        ('mixed-wrap-anchor-reference', 'f140b30a8e3b023359985dd434de593acb0e4f8468ce67d77d49733c5915819b',
         mixed_square_overlap_reference_variants()),
        ('fixed-picture-mixed-wrap-overlap', 'badafacc1b902b1d6f4760b8fb1e985e5cb731004def2e16a8b763258cb1d03e',
         page_fixed_mixed_wrap_variants()),
        ('fixed-picture-contour-overlap', '164405a9dd131a12ecd32de622dcd3a813c9814662f85f59ced78b58e3667d40',
         page_fixed_contour_overlap_variants()),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
            {name for name, *_ in variants}, output_dir, native_executable, system_fonts,
            ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
        )


def check_picture_first_full_width_overlap_flags(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_vertical_wrap_cases import picture_first_vertical_variants

    check_capture(
        CAPTURE_ROOT / 'picture-first-full-width-overlap-flags' / f'word-{WORD_VERSION}.zip',
        '75f58af6323dae0437fd5152026c74b8a97bae59d4703e9802dddc781381bd00',
        {name for name, *_ in picture_first_vertical_variants(('01', '10'))},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_short_picture_first_vertical_wrap(output_dir, native_executable, system_fonts):
    from generate_windows_mixed_vertical_wrap_cases import short_picture_first_wrap_variants

    check_capture(
        CAPTURE_ROOT / 'short-picture-first-vertical-wrap' / f'word-{WORD_VERSION}.zip',
        '1a6976b1705dfb0fb6e4d7c7508a6bb9c3faaaf4ea69a2a1c48171ad49264b4f',
        {name for name, *_ in short_picture_first_wrap_variants()}, output_dir, native_executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        independent_print_layout=True, compare_vector_shapes=compare_mixed_drawing_bounds,
    )


def check_page_split_pictures(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_page_split_picture_cases import page_split_picture_variants

    check_capture(
        CAPTURE_ROOT / 'page-split-picture-anchors' / f'word-{WORD_VERSION}.zip',
        '8c10298149e39950d59f32db6d2badf731e7fa8165ac7c718710d497478376e9',
        {name for name, *_ in page_split_picture_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True, single_picture=True),
    )


def check_in_paragraph_picture_wrap(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_in_paragraph_picture_cases import in_paragraph_picture_variants

    check_capture(
        CAPTURE_ROOT / 'in-paragraph-picture-wrap' / f'word-{WORD_VERSION}.zip',
        '97d0cb945319fb8a70a6b497e11edb727d654b0828ee0d3af3268d9a398214c3',
        {name for name, *_ in in_paragraph_picture_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True),
    )



def check_inline_picture_rotation(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_inline_rotation_cases import inline_rotation_variants

    check_capture(
        CAPTURE_ROOT / 'inline-picture-rotation' / f'word-{WORD_VERSION}.zip',
        'adcbe748f961fa9b94590ffdcfcd8e67263fba1da81199034a5eb746787a1dfc',
        {name for name, *_ in inline_rotation_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True,
                                      allow_transparent_padding=True, grid_edge_tolerance=.01),
    )


def check_picture_reference_areas(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_cell_picture_control_cases import (
        cell_fixed_margin_variants,
        cell_vertical_padding_variants,
        cell_vertical_picture_variants,
    )
    from generate_windows_local_picture_anchor_cases import (
        cell_padding_alignment_variants,
        character_relative_picture_variants,
        line_relative_picture_variants,
        paragraph_relative_picture_variants,
        wrapped_text_anchor_variants,
    )
    from generate_windows_vertical_picture_cases import (
        vertical_picture_rule_variants,
        vertical_picture_variants,
    )

    for group, digest, variants in (
        ('wrapped-text-anchor-pictures', 'ec355220adb1eb910902e5788eff9cfef76dc5d81b1c6f7dd301e5afb6bf3f56',
         wrapped_text_anchor_variants),
        ('line-relative-pictures', '178b37f29da56db71a7b75a5d34b8093d25d58db4e471206f2c81329fe3fb13d',
         line_relative_picture_variants),
        ('character-relative-pictures', '6c7848d73ee8a072ff54c2aaa5d08dd0cb806db9924df62f2cb89c9482820e66',
         character_relative_picture_variants),
        ('paragraph-relative-pictures', '096fcf9478bcb942c172b8f301533c53b3269814448a75e8794aff9b7f6f8fde',
         paragraph_relative_picture_variants),
        ('cell-padding-aligned-pictures', '51ce8d3c437eeaa76c3ee1c490a24c0526fa9a0ad0c476cb260d45df047859ba',
         cell_padding_alignment_variants),
        ('cell-fixed-margin-pictures', '35bc9ecaf61de411bff426a9c7e6e4f5d68e3886735633b92c6c56b45b6e6a2d',
         cell_fixed_margin_variants),
        ('cell-vertical-padding-pictures', '9da6317b44d9b08caed27c8c7cb5cb4bd678fa638163ac39ab7b5f43bf1e4a2b',
         cell_vertical_padding_variants),
        ('cell-vertical-pictures', 'b7f9e189283d4c111cfb72037bda988186fd648753be4f4ab64a21fc949f85d2',
         cell_vertical_picture_variants),
        ('vertical-facing-pictures', '822dd9581b370ad7e98f81359f580b08c4744dd0fc58d84b0e97d5f61c481b14',
         vertical_picture_variants),
        ('vertical-picture-page-rules', '40c866e09f54b8774ae420fdaee039928e45c5bbb5ad33c7cbfb9a889d0edcf1',
         vertical_picture_rule_variants),
    ):
        capture = CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip'
        check_capture(
            capture, digest, {name for name, *_ in variants()}, output_dir, native_executable,
            system_fonts, ('--without-page-image',), page_size_tolerance=.05,
            independent_print_layout=True,
            compare_vector_shapes=partial(compare_facing_picture_bounds, raster_grid=True),
        )


def check_facing_cell_pictures_and_math(output_dir, native_executable, system_fonts):
    from functools import partial

    from generate_windows_cell_margin_picture_cases import cell_margin_picture_variants
    from generate_windows_facing_cell_picture_cases import facing_cell_picture_variants
    from generate_windows_facing_math_cases import facing_math_variants

    for group, digest, variants, shapes in (
        ('facing-cell-pictures', '522263363460017e1d3ae2f6b5f8b96008363b819cc3753a8470d08f6d219d04',
         facing_cell_picture_variants, partial(compare_facing_picture_bounds, raster_grid=True)),
        ('facing-cell-margin-pictures', '7b9e37ae1752353aee71a26ab261f40cd8ab10e5e4e6c3586c1bd13afa671e19',
         cell_margin_picture_variants, partial(compare_facing_picture_bounds, raster_grid=True)),
        ('facing-display-math', 'a20abf077e6be3ab9097b164ea63477530ccfa78628c8a0c193acabaa6455720',
         facing_math_variants, None),
    ):
        capture = CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip'
        check_capture(capture, digest, {name for name, *_ in variants()}, output_dir, native_executable,
                      system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=shapes)


def check(output_dir, native_executable, system_fonts, *, picture_tab_mode='include'):
    for cohort, digest, prefix, cases, native_options in CAPTURES:
        expected = {
            f'{prefix}{name}-compat{mode}'
            for name in cases()
            for mode in MODES
        }
        check_capture(
            CAPTURE_ROOT / cohort / f'word-{WORD_VERSION}.zip', digest, expected,
            output_dir, native_executable, system_fonts, native_options,
        )
    check_mirrored_table_page_flow(output_dir, native_executable, system_fonts)
    check_floating_facing_anchors(output_dir, native_executable, system_fonts)
    check_floating_facing_flow(output_dir, native_executable, system_fonts)
    check_facing_paragraph_frames(output_dir, native_executable, system_fonts)
    check_facing_drawings(output_dir, native_executable, system_fonts)
    check_picture_reference_areas(output_dir, native_executable, system_fonts)
    check_picture_layers(output_dir, native_executable, system_fonts)
    check_picture_stacks(output_dir, native_executable, system_fonts)
    check_floating_picture_overlap(output_dir, native_executable, system_fonts)
    check_picture_overlap_layer_flags(output_dir, native_executable, system_fonts)
    check_three_picture_overlaps(output_dir, native_executable, system_fonts)
    check_overlap_boundaries(output_dir, native_executable, system_fonts)
    check_fixed_top_bottom_lookahead(output_dir, native_executable, system_fonts)
    check_fixed_top_bottom_references(output_dir, native_executable, system_fonts)
    check_fixed_picture_flow_controls(output_dir, native_executable, system_fonts)
    check_fixed_picture_explicit_flow(output_dir, native_executable, system_fonts)
    check_fixed_picture_automatic_flow(output_dir, native_executable, system_fonts)
    check_fixed_picture_break_anchor_order(output_dir, native_executable, system_fonts)
    check_fixed_picture_break_sequences(output_dir, native_executable, system_fonts)
    check_fixed_picture_page_then_column(output_dir, native_executable, system_fonts)
    check_fixed_picture_column_page_flow(output_dir, native_executable, system_fonts)
    check_fixed_picture_leading_column_positions(output_dir, native_executable, system_fonts)
    check_fixed_picture_legacy_column_positions(output_dir, native_executable, system_fonts)
    check_fixed_picture_column_section_controls(output_dir, native_executable, system_fonts)
    check_fixed_picture_continuous_sections(output_dir, native_executable, system_fonts)
    check_fixed_picture_continuous_page_fit(output_dir, native_executable, system_fonts)
    check_fixed_picture_terminal_overflow(output_dir, native_executable, system_fonts)
    check_continuous_picture_pairs(output_dir, native_executable, system_fonts)
    check_continuous_separate_picture_anchors(output_dir, native_executable, system_fonts)
    check_continuous_picture_bridges(output_dir, native_executable, system_fonts)
    check_continuous_text_page_controls(output_dir, native_executable, system_fonts)
    check_continuous_text_column_breaks(output_dir, native_executable, system_fonts)
    check_continuous_text_page_wrap(output_dir, native_executable, system_fonts)
    check_continuous_short_page_controls(output_dir, native_executable, system_fonts)
    check_continuous_short_page_column_flow(output_dir, native_executable, system_fonts)
    check_continuous_short_page_column_overflow(output_dir, native_executable, system_fonts)
    check_continuous_short_page_boundaries(output_dir, native_executable, system_fonts)
    check_three_column_text_page_controls(output_dir, native_executable, system_fonts)
    check_three_column_text_page_fit(output_dir, native_executable, system_fonts)
    check_three_column_text_page_final_column(output_dir, native_executable, system_fonts)
    check_page_break_drawing_pair_controls(output_dir, native_executable, system_fonts)
    check_page_break_drawing_anchor_columns(output_dir, native_executable, system_fonts)
    check_page_break_drawing_anchor_short_pages(output_dir, native_executable, system_fonts)
    check_paired_fixed_anchor_height_controls(output_dir, native_executable, system_fonts)
    check_paired_fixed_anchor_paper_edge(output_dir, native_executable, system_fonts)
    check_paired_fixed_anchor_no_overlap(output_dir, native_executable, system_fonts)
    check_paired_fixed_anchor_horizontal_references(output_dir, native_executable, system_fonts)
    check_paired_fixed_anchor_column_controls(output_dir, native_executable, system_fonts)
    check_paired_fixed_anchor_column_contact(output_dir, native_executable, system_fonts)
    check_paired_fixed_anchor_mixed_runs(output_dir, native_executable, system_fonts)
    check_mixed_picture_run_controls(output_dir, native_executable, system_fonts)
    check_mixed_picture_run_vml(output_dir, native_executable, system_fonts)
    check_mixed_picture_exact_lines(output_dir, native_executable, system_fonts)
    check_inline_picture_pairs(output_dir, native_executable, system_fonts)
    check_exact_line_text_alignment(output_dir, native_executable, system_fonts)
    check_word_content_compatibility(output_dir, native_executable, system_fonts)
    check_proportional_line_alignment(output_dir, native_executable, system_fonts)
    check_proportional_picture_only(output_dir, native_executable, system_fonts)
    check_proportional_page_fit(output_dir, native_executable, system_fonts)
    check_kept_proportional_lines(output_dir, native_executable, system_fonts)
    check_bordered_proportional_pictures(
        output_dir, native_executable, system_fonts, picture_tab_mode=picture_tab_mode,
    )
    check_mixed_line_alignment(output_dir, native_executable, system_fonts)
    check_flexible_line_alignment(output_dir, native_executable, system_fonts)
    check_flexible_picture_page_fit(output_dir, native_executable, system_fonts)
    check_raster_paper_edge_controls(output_dir, native_executable, system_fonts)
    check_raster_paper_edge_contacts(output_dir, native_executable, system_fonts)
    check_behind_text_anchor_pictures(output_dir, native_executable, system_fonts)
    check_text_anchored_picture_flow(output_dir, native_executable, system_fonts)
    check_square_picture_wrap_sides(output_dir, native_executable, system_fonts)
    check_rotated_picture_frames(output_dir, native_executable, system_fonts)
    check_rotated_picture_alignment(output_dir, native_executable, system_fonts)
    check_contour_anchored_pictures(output_dir, native_executable, system_fonts)
    check_contour_text_segments(output_dir, native_executable, system_fonts)
    check_modern_contour_pictures(output_dir, native_executable, system_fonts)
    check_rotated_picture_contours(output_dir, native_executable, system_fonts)
    check_contour_picture_wrap_sides(output_dir, native_executable, system_fonts)
    check_contour_picture_distances(output_dir, native_executable, system_fonts)
    check_horizontal_contour_distances(output_dir, native_executable, system_fonts)
    check_picture_distance_precedence(output_dir, native_executable, system_fonts)
    check_shape_wrap_distances(output_dir, native_executable, system_fonts)
    check_shape_contour_contacts(output_dir, native_executable, system_fonts)
    check_mixed_drawing_overlaps(output_dir, native_executable, system_fonts)
    check_square_drawing_collisions(output_dir, native_executable, system_fonts)
    check_rotated_mixed_drawing_collisions(output_dir, native_executable, system_fonts)
    check_mixed_line_anchors(output_dir, native_executable, system_fonts)
    check_line_alignment_boundaries(output_dir, native_executable, system_fonts)
    check_natural_drawing_collisions(output_dir, native_executable, system_fonts)
    check_auto_terminal_mark_lines(output_dir, native_executable, system_fonts)
    check_manual_empty_bands(output_dir, native_executable, system_fonts)
    check_single_line_shapes(output_dir, native_executable, system_fonts)
    check_lookahead_auto_lines(output_dir, native_executable, system_fonts)
    check_single_shape_offsets(output_dir, native_executable, system_fonts)
    check_line_shape_controls(output_dir, native_executable, system_fonts)
    check_line_shape_top_bottom(output_dir, native_executable, system_fonts)
    check_line_top_bottom_offsets(output_dir, native_executable, system_fonts)
    check_mixed_vertical_wrap_controls(output_dir, native_executable, system_fonts)
    check_mixed_vertical_wrap(output_dir, native_executable, system_fonts)
    check_short_mixed_vertical_wrap(output_dir, native_executable, system_fonts)
    check_picture_first_square_controls(output_dir, native_executable, system_fonts)
    check_picture_first_square_lookahead(output_dir, native_executable, system_fonts)
    check_line_square_overlap_flags(output_dir, native_executable, system_fonts)
    check_mixed_wrap_overlap_references(output_dir, native_executable, system_fonts)
    check_picture_first_vertical_wrap(output_dir, native_executable, system_fonts)
    check_picture_first_full_width_overlap_flags(output_dir, native_executable, system_fonts)
    check_short_picture_first_vertical_wrap(output_dir, native_executable, system_fonts)
    check_page_split_pictures(output_dir, native_executable, system_fonts)
    check_in_paragraph_picture_wrap(output_dir, native_executable, system_fonts)
    check_inline_picture_rotation(output_dir, native_executable, system_fonts)
    check_facing_cell_pictures_and_math(output_dir, native_executable, system_fonts)
    check_display_math_style_size(output_dir, native_executable, system_fonts)


def check_display_math_style_size(output_dir, native_executable, system_fonts):
    from generate_windows_display_math_size_cases import display_math_size_variants

    check_capture(
        CAPTURE_ROOT / 'display-math-style-size' / f'word-{WORD_VERSION}.zip',
        'b427bc824980c38d9fc0d9f7f04bce22994361d9d17f7ff2c5e19ab8bc958eda',
        {name for name, _, _ in display_math_size_variants()},
        output_dir, native_executable, system_fonts, ('--without-page-image',),
        independent_print_layout=True,
    )


def check_in_parallel(script, arguments, jobs):
    """Runs `script` `jobs` times, each on its share of the captures."""
    with tempfile.TemporaryDirectory() as directory:
        reports = [Path(directory) / f'{index}.json' for index in range(jobs)]
        workers = [
            subprocess.Popen([
                sys.executable, '-u', script, *arguments, '--jobs', str(jobs),
                '--share', str(index), '--share-report', str(report),
            ])
            for index, report in enumerate(reports)
        ]
        # Wait for all of them, so one failure does not hide another.
        codes = [worker.wait() for worker in workers]
        require(not any(codes), f'Parallel checks failed with exit codes {codes}')
        require_every_capture_checked([json.loads(report.read_text()) for report in reports])


def require_every_capture_checked(reports):
    seen = {report['seen'] for report in reports}
    taken = sum(report['taken'] for report in reports)
    require(len(seen) == 1 and seen == {taken} and taken > 0,
            f'Parallel checks did not cover every capture once: {reports}')
    print(f'{taken} captures checked by {len(reports)} processes')


def add_share_arguments(parser):
    parser.add_argument('--jobs', type=int, default=1, help='Processes to share the captures between.')
    parser.add_argument('--share', type=int, help=argparse.SUPPRESS)
    parser.add_argument('--share-report', type=Path, help=argparse.SUPPRESS)


def check_with_jobs(script, arguments, args, check):
    """Calls `check(args)`, sharing its captures between `args.jobs` processes."""
    global CAPTURE_SHARE
    require(args.jobs >= 1, '--jobs must be at least 1')
    if args.jobs > 1 and args.share is None:
        check_in_parallel(script, arguments, args.jobs)
        return
    if args.share is not None:
        CAPTURE_SHARE = CaptureShare(args.share, args.jobs)
    check(args)
    if CAPTURE_SHARE is not None:
        args.share_report.write_text(json.dumps({'seen': CAPTURE_SHARE.seen, 'taken': CAPTURE_SHARE.taken}))


def main(arguments):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--native-executable', type=Path)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--system-fonts', action='store_true')
    parser.add_argument(
        '--picture-tab-regressions', choices=('include', 'only', 'skip'), default='include',
        help='Run only the fixed-picture tab gate or skip that gate in a full run.',
    )
    add_share_arguments(parser)
    check_with_jobs(__file__, arguments, parser.parse_args(arguments), check_selected)


def check_selected(args):
    verifier = check_bordered_proportional_pictures if args.picture_tab_regressions == 'only' else check
    verifier(
        args.output_directory.resolve(),
        args.native_executable.resolve() if args.native_executable else None,
        args.system_fonts, picture_tab_mode=args.picture_tab_regressions,
    )


if __name__ == '__main__':
    main(sys.argv[1:])
