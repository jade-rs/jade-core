"""Compare unequal column flow with the original Windows Word captures."""
import argparse
from pathlib import Path

from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture
from generate_windows_page_break_cases import MODES
from generate_windows_unequal_column_flow_cases import (
    PREFIX, aligned_edge_cases, aligned_overhang_cases, cases, long_aligned_overhang_cases,
    narrow_latin_bracket_cases, unbroken_decimal_tab_cases, wrapped_aligned_tab_cases,
    wrapped_decimal_tab_cases,
)


CAPTURES = (
    ('unequal-column-flow', '4099d7867f910ba9e7ce800e24157660a432192fb76a67fb0a5b1d322b0d9d2b',
     cases),
    ('aligned-tab-line-edge', 'c59dada619b5b854abe278a9e2f20683fd4c75de2bd9cb162b5516cac55e5832',
     aligned_edge_cases),
    ('aligned-tab-outside-line-edge', '08041ea2c98cc2ccb07b66ed2350fab88ff16bbb4d1b918e6b3d847a100a7e77',
     aligned_overhang_cases),
    ('aligned-long-tab-outside-line-edge', 'a4bca328283b43dc5b658d9d227e495b3fb6c9f2e2d7fe4ed38a04edce653730',
     long_aligned_overhang_cases),
    ('wrapped-aligned-tab-fields', '69c82e0d8cb6d8f9e3c4162f0000a0d7fb2537a390d123d7bc07a19329f7c4ae',
     wrapped_aligned_tab_cases),
    ('wrapped-decimal-tab-fields', '3ca719c838248da1f30ee66d21f42a0ab0f35c1237ec493456ca8a1cf11daf47',
     wrapped_decimal_tab_cases),
    ('unbroken-decimal-tab-fields', '32387c5eae927cab9ebb5947c37082d292686bd7953e278292d58cb810a937d5',
     unbroken_decimal_tab_cases),
    ('narrow-latin-brackets', '3f80d0cb30b8b494549f7e4260d103020cff2f255e4dcb77865a457f34db4aff',
     narrow_latin_bracket_cases),
)


def check(output_directory, native_executable=None, system_fonts=False):
    for name, digest, fixture_cases in CAPTURES:
        expected = {
            f'word-windows-edge-{PREFIX}{case}-compat{mode}'
            for case in fixture_cases()
            for mode in MODES
        }
        check_capture(
            CAPTURE_ROOT / name / f'word-{WORD_VERSION}.zip',
            digest, expected, output_directory, native_executable, system_fonts,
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
