"""Compare Windows Word print output for the section footer unlink sequence."""

import argparse
from pathlib import Path

from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture

ARCHIVE_SHA256 = 'd909cd751124c0514f82dbc9aa5e5517cbae3d666dec7d78e509fa50cd188305'
NAMES = {
    f'word-windows-edge-footer-unlink-{phase}'
    for phase in ('before', 'replaced', 'split', 'unlinked', 'edited')
}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path, required=True)
    parser.add_argument('--system-fonts', action='store_true')
    args = parser.parse_args()
    check_capture(CAPTURE_ROOT / 'footer-unlink' / f'word-{WORD_VERSION}.zip', ARCHIVE_SHA256,
                  NAMES, args.output_directory.resolve(), args.native_executable.resolve(),
                  args.system_fonts, ('--without-page-image',), page_size_tolerance=.05,
                  independent_print_layout=True)
