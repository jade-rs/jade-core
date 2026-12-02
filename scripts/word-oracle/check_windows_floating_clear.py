"""Compare Windows Word text-wrapping breaks and their floating shape frames."""

import argparse
from pathlib import Path

from check_windows_manual_page_breaks import CAPTURE_ROOT, WORD_VERSION, check_capture
from check_windows_textbox_autofit import compare_frames
from generate_windows_floating_clear_cases import CLEARS, MODES, PREFIX, SIDES, positions, sweep_positions
from generate_windows_floating_lane_cases import GAPS_PT, PREFIX as LANE_PREFIX
from generate_windows_floating_whole_word_cases import CASES as WORD_CASES, PREFIX as WORD_PREFIX

ARCHIVE_SHA256 = '750aedc5aff83c9dcbac061e8959d4b691bdb11aecc5f329accd820452975f01'
CENTERED_SHA256 = '04dd346a8f2c5acdd1b198ee191fe216460cd6296523de4a91f6bc18f895fb4f'
LANES_SHA256 = '828edb05f5df7fc104a7cc7dc03e65ac157bd0e2f5cee9d7088500347fe40f1e'
OFFSET_SWEEP_SHA256 = '1158677fec509d46735938178783ea676802ee15dc3bf133a670e13eeeaf2a7c'
WHOLE_WORDS_SHA256 = '2091429661f6b78d92afcb3e60b1bb20fd9ea089a368afd7f61c56f68a5848a4'


def check(output, executable, system_fonts):
    expected = {'floating-square-wrap-clear-break'}
    expected.update(
        f'{PREFIX}{side}-{clear}-compat{mode}'
        for side in SIDES for clear in CLEARS for mode in MODES
    )
    centered = {
        f'{PREFIX}{position}-{clear}-compat{mode}'
        for position, _, clears in positions() if position not in SIDES
        for clear in clears for mode in MODES
    }
    lanes = {f'{LANE_PREFIX}{side}-{round(gap * 10):03d}-compat{mode}'
             for side in SIDES for gap in GAPS_PT for mode in MODES}
    offsets = {f'{PREFIX}{position}-{clear}-compat{mode}'
               for position, _, clears in sweep_positions()
               for clear in clears for mode in MODES}
    whole_words = {f'{WORD_PREFIX}{case[0]}-compat{mode}'
                   for case in WORD_CASES for mode in MODES}
    for group, digest, cases in (
        ('floating-clear-breaks', ARCHIVE_SHA256, expected),
        ('floating-clear-centered', CENTERED_SHA256, centered),
        ('floating-square-wrap-lanes', LANES_SHA256, lanes),
        ('floating-clear-offset-sweep', OFFSET_SWEEP_SHA256, offsets),
        ('floating-square-wrap-whole-words', WHOLE_WORDS_SHA256, whole_words),
    ):
        check_capture(
            CAPTURE_ROOT / group / f'word-{WORD_VERSION}.zip',
            digest, cases, output, executable, system_fonts,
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
