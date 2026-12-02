"""Compare Windows Word text box frames and glyph origins."""

import argparse
from pathlib import Path

import pymupdf

from check_platform_coordinates import require
from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture
from generate_windows_textbox_autofit_cases import MODES, PREFIX, cases
from generate_windows_textbox_autofit_preset_cases import PREFIX as PRESET_PREFIX, cases as preset_cases

ARCHIVE_SHA256 = '85a48afb1648e7d37e37a2cc2a4426fe1d8fa017acb5ff1ff8d3a87e05776793'
PRESETS_SHA256 = 'ffdad2dc407fb06b6eac7a0c42a53a4c72f52aad71a4f6e9f3e19b50ad328e84'


def stroked_shapes(path):
    with pymupdf.open(path) as pdf:
        return sorted((page.number + 1, *shape['rect'], shape['width'])
                      for page in pdf for shape in page.get_drawings()
                      if shape['type'] in ('s', 'fs')
                      and shape['rect'].width > 30 and shape['rect'].height > 1)


def compare_frames(word_pdf, native_pdf, name):
    expected = stroked_shapes(word_pdf)
    actual = stroked_shapes(native_pdf)
    require(bool(expected) and len(actual) == len(expected),
            f'{name}: number of shape frames differs from Word')
    for word, jade in zip(expected, actual):
        require(word[0] == jade[0] and all(abs(a - b) <= .375 for a, b in zip(word[1:], jade[1:])),
                f'{name}: shape frame differs from Word: {word} vs {jade}')


def check(output, executable, system_fonts):
    expected = {'textbox-autofit'}
    expected.update(f'{PREFIX}{name}-compat{mode}' for name, _ in cases() for mode in MODES)
    check_capture(
        CAPTURE_ROOT / 'textbox-autofit' / f'word-{WORD_VERSION}.zip',
        ARCHIVE_SHA256, expected, output, executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        compare_vector_shapes=compare_frames, project_text_clipping=True,
        independent_print_layout=True,
    )
    presets = {f'{PRESET_PREFIX}{name}-compat{mode}' for name, _, _ in preset_cases() for mode in MODES}
    check_capture(
        CAPTURE_ROOT / 'textbox-autofit-presets' / f'word-{WORD_VERSION}.zip',
        PRESETS_SHA256, presets, output, executable, system_fonts,
        ('--without-page-image',), page_size_tolerance=.05,
        compare_vector_shapes=compare_frames, project_text_clipping=True,
        independent_print_layout=True,
    )


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-directory', type=Path, required=True)
    parser.add_argument('--native-executable', type=Path)
    parser.add_argument('--system-fonts', action='store_true')
    args = parser.parse_args()
    check(args.output_directory.resolve(),
          args.native_executable.resolve() if args.native_executable else None, args.system_fonts)
