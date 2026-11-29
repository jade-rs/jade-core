"""Compare unequal column flow with the original Windows Word captures."""
import argparse
from pathlib import Path

from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture
from generate_windows_page_break_cases import MODES
from generate_windows_unequal_column_flow_cases import PREFIX, cases


def check(output_directory, native_executable=None, system_fonts=False):
    expected = {
        f'word-windows-edge-{PREFIX}{case}-compat{mode}'
        for case in cases()
        for mode in MODES
    }
    check_capture(
        CAPTURE_ROOT / 'unequal-column-flow' / f'word-{WORD_VERSION}.zip',
        '4099d7867f910ba9e7ce800e24157660a432192fb76a67fb0a5b1d322b0d9d2b',
        expected, output_directory, native_executable, system_fonts,
        native_options=('--without-page-image',),
        # Word's PDF rounds the custom 400 × 194 pt sheet to 399.96 × 194.04.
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
