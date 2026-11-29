"""Verify the original Windows Word captures for unequal column flow."""
import argparse
from pathlib import Path

from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture
from generate_windows_page_break_cases import MODES
from generate_windows_unequal_column_flow_cases import PREFIX, cases


def check(output_directory):
    expected = {
        f'word-windows-edge-{PREFIX}{case}-compat{mode}'
        for case in cases()
        for mode in MODES
    }
    check_capture(
        CAPTURE_ROOT / 'unequal-column-flow' / f'word-{WORD_VERSION}.zip',
        '4099d7867f910ba9e7ce800e24157660a432192fb76a67fb0a5b1d322b0d9d2b',
        expected, output_directory, native_executable=None, system_fonts=False,
        native_options=(),
    )


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    check(parser.parse_args().output_directory.resolve())
