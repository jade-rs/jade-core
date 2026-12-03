"""Check Windows Word print geometry for row insertions and height rules."""

import argparse
from pathlib import Path

import pymupdf

from check_platform_coordinates import require
from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture
from generate_windows_table_row_transition_cases import GROWING_ROW_ORDERS, aligned_cases, cases

ARCHIVE_SHA256 = '8f031f1d75f3e74303dcb7a1d651e055ea8370da08e2ec423e34e425160e30f9'
TRANSITIONS_SHA256 = 'bbafcc3b0c9b0f3904ac9d0ad0483b70c8a78d85c29f7eea32560841bcad9cf8'
GROWING_SHA256 = 'ef4af3c2f0f3738a37ec930251db936c7b13796a390321c1f94a712b3fe778d8'
VERTICAL_SHA256 = 'ad0b65221f5c18cd9d5d64376d2bdefff42a270b54ccbea817becab7bd73eaf0'
NAMES = {f'word-windows-edge-row-edit-{side}-{row}-compat{mode}'
         for mode in (12, 14, 15) for row in (1, 2, 3) for side in ('above', 'below')}


def horizontal_rules(path):
    """Return the horizontal grid line centres in PDF points."""
    with pymupdf.open(path) as document:
        return sorted({round((shape['rect'].y0 + shape['rect'].y1) * .5, 2)
                       for shape in document[0].get_drawings()
                       if shape['rect'].width > 25 and shape['rect'].height < 2})


def compare_horizontal_rules(word_pdf, native_pdf, name):
    word = horizontal_rules(word_pdf)
    native = horizontal_rules(native_pdf)
    expected_count = 5 if name in NAMES else 2 if '-border0-' in name else 4
    require(len(word) == len(native) == expected_count
            and all(abs(a - b) <= .375 for a, b in zip(word, native)),
            f'{name}: Word horizontal rules {word}, JADE {native}')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path, required=True)
    parser.add_argument('--system-fonts', action='store_true')
    args = parser.parse_args()
    groups = [('table-row-edits', ARCHIVE_SHA256, NAMES),
              ('table-row-transitions', TRANSITIONS_SHA256, {name for name, *_ in cases()}),
              ('table-row-growing-transitions', GROWING_SHA256,
               {name for name, *_ in cases(GROWING_ROW_ORDERS)}),
              ('table-row-vertical-alignment', VERTICAL_SHA256,
               {name for name, *_ in aligned_cases()})]
    for group, digest, names in groups:
        check_capture(CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip', digest,
                      names.copy(), args.output_directory.resolve() / group,
                      args.native_executable.resolve(), args.system_fonts,
                      ('--without-page-image',), page_size_tolerance=.05,
                      independent_print_layout=True, compare_vector_shapes=compare_horizontal_rules)
