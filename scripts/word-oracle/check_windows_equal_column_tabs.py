"""Compare aligned tab fields with the original Windows Word captures."""

import argparse
from pathlib import Path

from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture
from generate_windows_equal_column_tab_cases import MODES, PREFIX
from generate_windows_leading_aligned_tab_cases import PREFIX as LEADING_PREFIX
from generate_windows_tab_anchor_cases import PREFIX as ANCHOR_PREFIX
from generate_windows_tab_leader_alignment_grid_cases import PREFIX as LEADER_GRID_PREFIX
from generate_windows_tab_leader_alignment_grid_cases import cases as tab_leader_grid_cases
from generate_windows_tab_leader_boundary_cases import PREFIX as LEADER_BOUNDARY_PREFIX
from generate_windows_tab_leader_boundary_cases import cases as tab_leader_boundary_cases
from generate_windows_tab_leader_cases import PREFIX as LEADER_PREFIX
from generate_windows_tab_leader_cases import cases as tab_leader_cases
from generate_windows_tab_leader_decimal_grid_cases import PREFIX as DECIMAL_LEADER_GRID_PREFIX
from generate_windows_tab_leader_decimal_grid_cases import cases as decimal_leader_grid_cases
from generate_windows_tab_leader_decimal_metric_cases import PREFIX as DECIMAL_METRIC_PREFIX
from generate_windows_tab_leader_decimal_metric_cases import cases as decimal_metric_cases
from generate_windows_tab_leader_variant_cases import PREFIX as LEADER_VARIANT_PREFIX
from generate_windows_tab_leader_variant_cases import cases as tab_leader_variant_cases


CAPTURES = (
    ('equal-column-authored-right-tabs', '45b09f67b04beb2bf3dd67e98672e0e814e941618afd151f614928e92db6ee44',
     PREFIX, ('authored-right',)),
    ('equal-column-positional-tabs', '29d26a20080a81b55925b9381865d0ee2272c91f5a0ac5316d2d33dc0fa4acee',
     PREFIX, ('positional-right-margin', 'positional-center-margin', 'positional-right-indent')),
    ('equal-column-authored-center-decimal-tabs', '228724cf622cd43a0467e3c917386e24b7dd83e262c66eb32d6ed32d7a34feb4',
     PREFIX, ('authored-center', 'authored-decimal')),
    ('leading-aligned-tabs', 'c4de2a77f3966059f7b9b5f9ef4f10f539e18d3184d46bd3c582cb9531510ae9',
     LEADING_PREFIX, ('center-2800', 'positional-center-1800', 'positional-right-2240')),
    ('tab-anchor-mixed-controls', '8c906507238fc5c28f4d7ad3b2051687bfa7cc125afe2bf1f5a49be57828d371',
     ANCHOR_PREFIX, ('center-then-right', 'left-then-decimal', 'right-then-indent-center',
                     'margin-right-with-indent')),
    ('aligned-tab-leaders', '07cac64a7c2309840223154d853b58a053bdf735b123c84e7966234b49d924c7',
     LEADER_PREFIX, tuple(name for name, _ in tab_leader_cases())),
    ('tab-leader-variants', '7dac70e6e4cde265b935f4878bd979f4d2d905cba3989cf937101a42ffb50791',
     LEADER_VARIANT_PREFIX, tuple(name for name, _, _ in tab_leader_variant_cases())),
    ('tab-leader-gap-boundaries', 'ea9cb68ee3a82a7a4b2475700f358f1d546ec84b29e4850038fec3d788ff9e97',
     LEADER_BOUNDARY_PREFIX, tuple(name for name, _, _ in tab_leader_boundary_cases())),
    ('tab-leader-alignment-grid', '835311cfbde5824208482db6531a57dd38bc6d4b2118a7fa1ee3b8f85f511ea4',
     LEADER_GRID_PREFIX, tuple(name for name, _, _ in tab_leader_grid_cases())),
    ('tab-leader-decimal-grid', '3a6c9f061ee6dff06d84410a4cb4f51ad7c8979323ed9b769d550cfb821b7b1a',
     DECIMAL_LEADER_GRID_PREFIX, tuple(name for name, _, _ in decimal_leader_grid_cases())),
    ('tab-leader-decimal-metrics', '67a2a52ae13bc939a732d2cab566aaccf5a75e01a51c6641e6dad0f4a1fceaeb',
     DECIMAL_METRIC_PREFIX, tuple(name for name, _, _ in decimal_metric_cases())),
)


def check(output_directory, native_executable=None, system_fonts=False):
    for name, digest, prefix, cases in CAPTURES:
        expected = {
            f'word-windows-edge-{prefix}{case}-compat{mode}'
            for case in cases
            for mode in MODES
        }
        check_capture(
            CAPTURE_ROOT / name / f'word-{WORD_VERSION}.zip',
            digest, expected, output_directory, native_executable, system_fonts,
            native_options=('--without-page-image',),
            page_size_tolerance=.05, require_pdf_reading_order=True,
        )


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path)
    parser.add_argument('--system-fonts', action='store_true')
    args = parser.parse_args()
    check(args.output_directory.resolve(),
          args.native_executable.resolve() if args.native_executable else None,
          args.system_fonts)
