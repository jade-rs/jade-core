"""Compare Windows Word table row origins across alignment modes."""

import argparse
from pathlib import Path

import pymupdf

from check_platform_coordinates import require
from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture
from generate_windows_table_row_cases import variants
from generate_windows_table_spaced_indent_cases import variants as spaced_variants

ARCHIVE_SHA256 = 'acc3850f2d343e3b3bf42869269d7540be5a436075c8378b7043c9d6ec90867d'

SPACED_ARCHIVE_SHA256 = '2c98691ac09921e0f2d2406723fb0f2941b5944b0de080661440f2526b0d9963'

def row_grid_x(path):
    """The three vertical border centres of each row, in page order."""
    with pymupdf.open(path) as document:
        rules = sorted((rect.y0, (rect.x0 + rect.x1) * .5)
                       for shape in document[0].get_drawings()
                       if (rect := shape['rect']).width < 1.5 and rect.height > 5)
    rows = []
    for y, x in rules:
        if rows and abs(y - rows[-1][0][0]) < 1.0:
            rows[-1].append((y, x))
        else:
            rows.append([(y, x)])
    return [sorted(x for _, x in row) for row in rows]


def compare_row_edges(word_pdf, native_pdf, name):
    expected = row_grid_x(word_pdf)
    actual = row_grid_x(native_pdf)
    require(len(actual) == len(expected) == 5, f'{name}: incorrect painted row count')
    for row, (word, jade) in enumerate(zip(expected, actual), start=1):
        require(len(word) == len(jade) == 3 and all(abs(a - b) <= .375 for a, b in zip(word, jade)),
                f'{name}: row {row} border positions differ: {word} vs {jade}')


def check(output, executable, system_fonts):
    check_capture(
        CAPTURE_ROOT / 'table-row-justification' / f'word-{WORD_VERSION}.zip',
        ARCHIVE_SHA256, {record[0] for record in variants()}, output, executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05, independent_print_layout=True,
        compare_vector_shapes=compare_row_edges,
    )
    check_capture(
        CAPTURE_ROOT / 'table-spaced-indentation' / f'word-{WORD_VERSION}.zip',
        SPACED_ARCHIVE_SHA256, {record[0] for record in spaced_variants()},
        output, executable, system_fonts, ('--without-page-image',),
        page_size_tolerance=.05, independent_print_layout=True,
    )


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path)
    parser.add_argument('--system-fonts', action='store_true')
    args = parser.parse_args()
    check(args.output_directory.resolve(),
          args.native_executable.resolve() if args.native_executable else None, args.system_fonts)
