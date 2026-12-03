"""Compare section endnote order, glyph positions and separator rules with Windows Word."""

import argparse
from pathlib import Path

from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture
from check_windows_note_rules import compare_rules, pdf_rules
from generate_windows_endnote_position_cases import CASES as POSITION_CASES, PREFIX as POSITION_PREFIX
from generate_windows_section_endnotes_cases import MODES, PREFIX, cases

ARCHIVE_SHA256 = 'e54d445b1b5168906d9f92f5f8e99a00dde361a618abe672a3408afbc7893e74'

POSITION_ARCHIVE_SHA256 = 'f88f4b1ec5486fafe6b92d0a370c860ba089a5b34711dafebfba5b53a8080d1f'

def compare_separators(word, native, name):
    compare_rules(pdf_rules(word), pdf_rules(native), name)


def check(output, executable, system_fonts):
    for cohort, digest, prefix, documents in (
        ('section-endnotes', ARCHIVE_SHA256, PREFIX, tuple(cases())),
        ('section-endnote-positions', POSITION_ARCHIVE_SHA256, POSITION_PREFIX, POSITION_CASES),
    ):
        expected = {f'{prefix}{name}-compat{mode}' for mode in MODES for name, *_ in documents}
        check_capture(
            CAPTURE_ROOT / cohort / f'word-{WORD_VERSION}.zip', digest,
            expected, output, executable, system_fonts, ('--without-page-image',),
            page_size_tolerance=.05, require_pdf_reading_order=True,
            compare_vector_shapes=compare_separators, independent_print_layout=True,
        )


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path)
    parser.add_argument('--system-fonts', action='store_true')
    args = parser.parse_args()
    check(args.output_directory.resolve(),
          args.native_executable.resolve() if args.native_executable else None, args.system_fonts)
