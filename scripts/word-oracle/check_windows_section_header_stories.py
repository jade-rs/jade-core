"""Compare section header stories with Windows Word Print Layout."""

import argparse
from pathlib import Path

from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture


CAPTURES = {
    'section-header-stories': (
        '1344be5dba0b87d65d68dc1d5536c4b822ed35556b35cbb1a5d8ee09ffe1b51b',
        {
            'two-section-inherited-header',
            'word-windows-section-header-empty-second-multipage',
            'word-windows-section-header-explicit-empty',
            'word-windows-section-header-explicit-override',
            'word-windows-section-header-inherited-both-multipage',
            'word-windows-section-header-inherited-first-multipage',
            'word-windows-section-header-inherited-second-multipage',
            'word-windows-section-header-override-second-multipage',
        },
    ),
    'section-header-variants': (
        'c21a0ef474abf8549e4c0b0462b316aaea5c944aaa2086169112247d285fad14',
        {
            'word-windows-section-header-continuous-empty',
            'word-windows-section-header-continuous-inherited',
            'word-windows-section-header-continuous-override',
            'word-windows-section-header-continuous-with-even',
            'word-windows-section-header-even-natural-numbering',
            'word-windows-section-header-even-restart-one',
            'word-windows-section-header-even-restart-two',
            'word-windows-section-header-first-inherited-disabled',
            'word-windows-section-header-first-inherited-enabled',
        },
    ),
}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path, required=True)
    args = parser.parse_args()
    for cohort, (digest, names) in CAPTURES.items():
        archive = CAPTURE_ROOT / cohort / f'word-{WORD_VERSION}-print-layout.zip'
        check_capture(archive, digest, names.copy(), args.output_directory.resolve(),
                      args.native_executable.resolve(), True, ('--without-page-image',),
                      print_layout_only=True)
